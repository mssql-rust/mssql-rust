//! Windows authentication through SSPI's `Negotiate` package, as ODBC and
//! ADO.NET log in: Kerberos when the server's SPN (`MSSQLSvc/host:port`, or
//! `Config::service_principal_name`) is registered in the domain, NTLM
//! otherwise. Used for both the current Windows identity
//! (`AuthMethod::Integrated`) and a named account (`AuthMethod::Windows`).
//!
//! Kerberos finishes in fewer legs than NTLM, so the login exchanges tokens
//! until SSPI says the context is complete, rather than assuming NTLM's
//! three messages. Ported from upstream Tiberius #465 (7005cf7), with its
//! FFI defects fixed: `CompleteAuthToken` ran on a freed output buffer, the
//! server's token was cast from `&[u8]` to `*mut`, identity strings had no
//! NUL terminator and an absent domain was a dangling pointer, the
//! exchange had no round cap, and the negotiated package wasn't reported.

use std::{ffi::c_void, ptr};
use tracing::{event, Level};
use windows_sys::Win32::Foundation::{
    SEC_E_OK, SEC_I_COMPLETE_AND_CONTINUE, SEC_I_COMPLETE_NEEDED, SEC_I_CONTINUE_NEEDED,
};
use windows_sys::Win32::Security::Authentication::Identity::{
    AcquireCredentialsHandleW, CompleteAuthToken, DeleteSecurityContext, FreeContextBuffer,
    FreeCredentialsHandle, InitializeSecurityContextW, QueryContextAttributesW, SecBuffer,
    SecBufferDesc, SecPkgContext_NegotiationInfoW, ISC_REQ_ALLOCATE_MEMORY,
    ISC_REQ_CONFIDENTIALITY, ISC_REQ_FLAGS, ISC_REQ_INTEGRITY, ISC_REQ_MUTUAL_AUTH,
    ISC_REQ_REPLAY_DETECT, ISC_REQ_SEQUENCE_DETECT, ISC_RET_MUTUAL_AUTH, SECBUFFER_TOKEN,
    SECBUFFER_VERSION, SECPKG_ATTR_NEGOTIATION_INFO, SECPKG_CRED_OUTBOUND, SECURITY_NATIVE_DREP,
};
use windows_sys::Win32::Security::Credentials::SecHandle;
use windows_sys::Win32::System::Rpc::{SEC_WINNT_AUTH_IDENTITY_UNICODE, SEC_WINNT_AUTH_IDENTITY_W};
use zeroize::Zeroizing;

const REQUIREMENTS: ISC_REQ_FLAGS = ISC_REQ_MUTUAL_AUTH
    | ISC_REQ_CONFIDENTIALITY
    | ISC_REQ_INTEGRITY
    | ISC_REQ_REPLAY_DETECT
    | ISC_REQ_SEQUENCE_DETECT
    | ISC_REQ_ALLOCATE_MEMORY;

/// The most `step` calls one login may make. Kerberos needs two at most and
/// NTLM inside SPNEGO three; a server that keeps answering past this is
/// refused rather than looped with forever. Upstream #458 uses 16 too.
pub(crate) const MAX_ROUNDS: usize = 16;

/// A named account's credentials, for `Negotiate::new`.
pub(crate) struct Account<'a> {
    pub(crate) user: &'a str,
    pub(crate) domain: Option<&'a str>,
    pub(crate) password: &'a str,
}

/// One client-side SSPI `Negotiate` context.
pub(crate) struct Negotiate {
    credentials: SecHandle,
    context: Option<SecHandle>,
    target: Vec<u16>,
    rounds: usize,
}

/// What one step of the exchange produced.
pub(crate) struct Step {
    /// The token to send to the server (may be empty).
    pub(crate) token: Vec<u8>,
    /// Whether the context is complete: nothing more is expected from the
    /// server.
    pub(crate) done: bool,
}

fn sspi_error(status: i32) -> crate::Error {
    std::io::Error::from_raw_os_error(status).into()
}

fn to_u32(len: usize, what: &str) -> crate::Result<u32> {
    u32::try_from(len)
        .map_err(|_| crate::Error::Conversion(format!("SSPI {what} is too long").into()))
}

/// `s` as a NUL-terminated UTF-16 string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// A NUL-terminated UTF-16 copy of `s`, and its length without the NUL,
/// which is what `SEC_WINNT_AUTH_IDENTITY_W` counts.
fn wide_with_len(s: &str, what: &str) -> crate::Result<(Vec<u16>, u32)> {
    let buf = wide(s);
    let len = to_u32(
        buf.len()
            .checked_sub(1)
            .ok_or_else(crate::num::overflow_for("sspi_identity_length"))?,
        what,
    )?;
    Ok((buf, len))
}

/// A buffer SSPI allocated, freed on drop.
struct SspiBuffer(*mut c_void);

impl Drop for SspiBuffer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: SSPI allocated it, and it is freed only here, once.
            unsafe { FreeContextBuffer(self.0) };
        }
    }
}

impl Negotiate {
    /// Credentials for the identity this process runs as (`None`), or for
    /// `account`, to authenticate to the service `spn`.
    pub(crate) fn new(spn: &str, account: Option<Account<'_>>) -> crate::Result<Self> {
        let package = wide("Negotiate");
        let mut credentials = SecHandle::default();

        // The identity's buffers live until AcquireCredentialsHandleW
        // returns; SSPI copies them. The password copy is wiped on drop.
        let mut user: Vec<u16>;
        let mut domain: Option<Vec<u16>>;
        let mut password: Zeroizing<Vec<u16>>;
        let identity = match account {
            Some(account) => {
                let user_len;
                (user, user_len) = wide_with_len(account.user, "user name")?;
                let mut domain_len = 0;
                domain = match account.domain {
                    Some(d) => {
                        let (buf, len) = wide_with_len(d, "domain")?;
                        domain_len = len;
                        Some(buf)
                    }
                    None => None,
                };
                let (buf, password_len) = wide_with_len(account.password, "password")?;
                password = Zeroizing::new(buf);
                Some(SEC_WINNT_AUTH_IDENTITY_W {
                    User: user.as_mut_ptr(),
                    UserLength: user_len,
                    // NULL, not an empty string, means "the default domain".
                    Domain: domain.as_mut().map_or(ptr::null_mut(), |d| d.as_mut_ptr()),
                    DomainLength: domain_len,
                    Password: password.as_mut_ptr(),
                    PasswordLength: password_len,
                    Flags: SEC_WINNT_AUTH_IDENTITY_UNICODE,
                })
            }
            None => None,
        };
        let auth_data: *const c_void = identity
            .as_ref()
            .map_or(ptr::null(), |i| ptr::from_ref(i).cast());

        // SAFETY: every pointer is valid for the call: the package name and
        // the identity's NUL-terminated buffers outlive it. `credentials` is
        // written on success only.
        let status = unsafe {
            AcquireCredentialsHandleW(
                ptr::null(),
                package.as_ptr(),
                SECPKG_CRED_OUTBOUND,
                ptr::null(),
                auth_data,
                None,
                ptr::null(),
                &mut credentials,
                ptr::null_mut(),
            )
        };
        if status != SEC_E_OK {
            return Err(sspi_error(status));
        }
        Ok(Self {
            credentials,
            context: None,
            target: wide(spn),
            rounds: 0,
        })
    }

    /// The next token: the first with `None`, then one for each token the
    /// server sent.
    pub(crate) fn step(&mut self, input: Option<&[u8]>) -> crate::Result<Step> {
        self.rounds = self
            .rounds
            .checked_add(1)
            .ok_or_else(crate::num::overflow_for("sspi_rounds"))?;
        if self.rounds > MAX_ROUNDS {
            return Err(crate::Error::Protocol(
                format!("SSPI Negotiate did not complete in {MAX_ROUNDS} rounds").into(),
            ));
        }

        // SSPI takes the input through a `*mut` pointer, so give it a copy
        // of its own rather than casting away the borrow's constness.
        let mut input_copy: Vec<u8> = input.map(<[u8]>::to_vec).unwrap_or_default();
        let mut input_buffer = SecBuffer {
            cbBuffer: to_u32(input_copy.len(), "server token")?,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: input_copy.as_mut_ptr().cast(),
        };
        let input_desc = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &mut input_buffer,
        };
        let mut output_buffer = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let mut output_desc = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &mut output_buffer,
        };
        let mut context = self.context.unwrap_or_default();
        let mut attributes = 0u32;

        // SAFETY: the handles are ours and live; the input buffer points at
        // `input_copy`, which outlives the call; the output buffer is
        // allocated by SSPI (ISC_REQ_ALLOCATE_MEMORY) and freed by `output`.
        let status = unsafe {
            InitializeSecurityContextW(
                &self.credentials,
                self.context.as_ref().map_or(ptr::null(), ptr::from_ref),
                self.target.as_ptr(),
                REQUIREMENTS,
                0,
                SECURITY_NATIVE_DREP,
                if input.is_some() {
                    &input_desc
                } else {
                    ptr::null()
                },
                0,
                &mut context,
                &mut output_desc,
                &mut attributes,
                ptr::null_mut(),
            )
        };
        let output = SspiBuffer(output_buffer.pvBuffer);

        if !matches!(
            status,
            SEC_E_OK | SEC_I_CONTINUE_NEEDED | SEC_I_COMPLETE_NEEDED | SEC_I_COMPLETE_AND_CONTINUE
        ) {
            return Err(sspi_error(status));
        }
        self.context = Some(context);

        // Before the output buffer is freed: CompleteAuthToken reads it.
        if status == SEC_I_COMPLETE_NEEDED || status == SEC_I_COMPLETE_AND_CONTINUE {
            // SAFETY: the context was just made; the descriptor points at
            // this step's output, still allocated.
            let completed = unsafe { CompleteAuthToken(&context, &output_desc) };
            if completed != SEC_E_OK {
                return Err(sspi_error(completed));
            }
        }

        let token = if output.0.is_null() {
            Vec::new()
        } else {
            let len = usize::try_from(output_buffer.cbBuffer).map_err(|_| {
                crate::Error::Conversion("SSPI token length does not fit in usize".into())
            })?;
            // SAFETY: SSPI wrote `cbBuffer` bytes at `pvBuffer`, which stays
            // allocated until `output` drops after this copy.
            unsafe { std::slice::from_raw_parts(output.0.cast::<u8>(), len) }.to_vec()
        };
        drop(output);

        let done = status == SEC_E_OK || status == SEC_I_COMPLETE_NEEDED;
        if done {
            event!(
                Level::DEBUG,
                package = self.negotiated_package().as_deref().unwrap_or("unknown"),
                mutual_auth = attributes & ISC_RET_MUTUAL_AUTH != 0,
                "SSPI Negotiate completed"
            );
        }
        Ok(Step { token, done })
    }

    /// The package Negotiate chose for the completed context, usually
    /// `Kerberos` or `NTLM`.
    pub(crate) fn negotiated_package(&self) -> Option<String> {
        let context = self.context.as_ref()?;
        let mut info = SecPkgContext_NegotiationInfoW::default();
        // SAFETY: the context is ours and live; `info` is the structure
        // SECPKG_ATTR_NEGOTIATION_INFO writes.
        let status = unsafe {
            QueryContextAttributesW(
                context,
                SECPKG_ATTR_NEGOTIATION_INFO,
                ptr::from_mut(&mut info).cast(),
            )
        };
        if status != SEC_E_OK || info.PackageInfo.is_null() {
            return None;
        }
        let package_info = SspiBuffer(info.PackageInfo.cast());
        // SAFETY: SSPI returned a valid SecPkgInfoW, alive until
        // `package_info` drops; `Name` is NUL-terminated.
        let name = unsafe {
            let name = (*info.PackageInfo).Name;
            if name.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *name.add(len) != 0 {
                len = len.checked_add(1)?;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(name, len))
        };
        drop(package_info);
        Some(name)
    }
}

impl Drop for Negotiate {
    fn drop(&mut self) {
        // SAFETY: both handles were made by SSPI and are released once.
        unsafe {
            if let Some(context) = &self.context {
                DeleteSecurityContext(context);
            }
            FreeCredentialsHandle(&self.credentials);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_strings_are_nul_terminated_and_counted_without_it() {
        let (buf, len) = wide_with_len("ab", "test").unwrap();
        assert_eq!(buf, [u16::from(b'a'), u16::from(b'b'), 0]);
        assert_eq!(len, 2);
        let (buf, len) = wide_with_len("", "test").unwrap();
        assert_eq!(buf, [0]);
        assert_eq!(len, 0);
    }

    /// The current identity's first Negotiate token: SPNEGO when Kerberos
    /// could be tried (ASN.1, 0x60), or a raw NTLM NEGOTIATE message
    /// ("NTLMSSP\0") where Negotiate went straight to NTLM (a workgroup
    /// machine, as CI's runner).
    #[test]
    fn the_first_token_is_spnego_or_ntlm() {
        let mut negotiate = Negotiate::new("MSSQLSvc/localhost:1433", None).unwrap();
        let step = negotiate.step(None).unwrap();
        assert!(!step.done, "a first token never completes the exchange");
        assert!(
            step.token.first() == Some(&0x60) || step.token.starts_with(b"NTLMSSP\0"),
            "{:02x?}",
            &step.token[..step.token.len().min(16)]
        );
    }

    /// A named account's credentials are taken without contacting anyone:
    /// a wrong password shows only when the server judges the exchange.
    /// Both with a domain and without one (a NULL domain).
    #[test]
    fn a_named_account_s_credentials_are_acquired() {
        for domain in [Some("NOWHERE"), None] {
            let account = Account {
                user: "nobody",
                domain,
                password: "not-checked-here",
            };
            let mut negotiate = Negotiate::new("MSSQLSvc/localhost:1433", Some(account)).unwrap();
            assert!(
                !negotiate.step(None).unwrap().token.is_empty(),
                "{domain:?}"
            );
        }
    }

    /// A server token SSPI can't parse is an error, not a panic.
    #[test]
    fn a_garbage_server_token_is_an_error() {
        let mut negotiate = Negotiate::new("MSSQLSvc/localhost:1433", None).unwrap();
        negotiate.step(None).unwrap();
        assert!(negotiate.step(Some(&[0xde, 0xad, 0xbe, 0xef])).is_err());
    }

    #[test]
    fn the_exchange_is_capped() {
        let mut negotiate = Negotiate::new("MSSQLSvc/localhost:1433", None).unwrap();
        negotiate.rounds = MAX_ROUNDS;
        assert!(matches!(
            negotiate.step(None),
            Err(crate::Error::Protocol(m)) if m.contains("rounds")
        ));
    }
}
