// The manual_unwrap_or_default lint fires on code darling's FromMeta derive
// generates for the #[darling(default)] field below, not on anything in
// this crate's own source, so it can't be fixed at the call site; the
// derive's expansion lives outside MacroArgs's own item scope.
#![allow(clippy::manual_unwrap_or_default)]

extern crate proc_macro;
use darling::FromMeta;

#[derive(Debug, FromMeta)]
struct MacroArgs {
    #[darling(default)]
    connection_string: Option<String>,
}

#[proc_macro_attribute]
pub fn test_on_runtimes(
    args: proc_macro::TokenStream,
    input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    let attr_args = match darling::ast::NestedMeta::parse_meta_list(args.into()) {
        Ok(v) => v,
        Err(e) => {
            return proc_macro::TokenStream::from(darling::Error::from(e).write_errors());
        }
    };

    let args = match MacroArgs::from_list(&attr_args) {
        Ok(v) => v,
        Err(e) => {
            return proc_macro::TokenStream::from(e.write_errors());
        }
    };

    let func = syn::parse_macro_input!(input as syn::ItemFn);

    let conn_str_ident_str = args.connection_string.unwrap_or_else(|| "CONN_STR".into());

    let conn_str_ident =
        proc_macro2::Ident::new(&conn_str_ident_str, proc_macro2::Span::call_site());

    let func_name = func.sig.ident.clone();
    // The second runtime was async-std until it was dropped (discontinued,
    // RUSTSEC-2025-0052); smol is its maintainers' recommended successor.
    let smol_test = quote::format_ident!("{}_{}", func_name, "smol");
    let tokio_test = quote::format_ident!("{}_{}", func_name, "tokio");

    let tokens = quote::quote! {
        #func

        #[test]
        fn #smol_test()-> Result<()> {
            LOGGER_SETUP.call_once(|| {
                let _ = env_logger::try_init();
            });
            smol::block_on(async {
                let config = mssql::Config::from_ado_string(&#conn_str_ident)?;
                let tcp = smol::net::TcpStream::connect(config.get_addr()).await?;
                tcp.set_nodelay(true)?;
                let mut client = mssql::Client::connect(config, tcp).await?;

                #func_name(client).await?;
                Ok(())
            })
        }

        #[test]
        fn #tokio_test()-> Result<()> {
            LOGGER_SETUP.call_once(|| {
                let _ = env_logger::try_init();
            });
            use tokio_util::compat::TokioAsyncWriteCompatExt;

            let mut rt = tokio::runtime::Runtime::new()?;

            rt.block_on(async {
                let config = mssql::Config::from_ado_string(&#conn_str_ident)?;
                let tcp = tokio::net::TcpStream::connect(config.get_addr()).await?;
                tcp.set_nodelay(true)?;
                let mut client = mssql::Client::connect(config, tcp.compat_write()).await?;

                #func_name(client).await?;
                Ok(())
            })
        }
    };

    proc_macro::TokenStream::from(tokens)
}
