//! Windows CP950 assigns private-use characters where the web Big5
//! repertoire has additional symbols. Verified byte by byte against
//! Chinese_Taiwan_Stroke_CI_AS in tests/varchar_parameters.rs.

// The four private-use blocks have 157 positions per row, trails
// 40..7E then A1..FE. The last block starts partway through row C6.
// Each entry gives the first and last wire code and the first Unicode
// scalar. Both sides are inclusive and the offsets are exact.
const BLOCKS: [(u16, u16, u16); 4] = [
    (0xfa40, 0xfefe, 0xe000),
    (0x8e40, 0xa0fe, 0xe311),
    (0x8140, 0x8dfe, 0xeeb8),
    (0xc6a1, 0xc8fe, 0xf6b1),
];

fn position(code: u16) -> Option<u16> {
    let [lead, trail] = code.to_be_bytes();
    let column = match trail {
        0x40..=0x7e => trail.checked_sub(0x40)?,
        0xa1..=0xfe => trail.checked_sub(0xa1)?.checked_add(63)?,
        _ => return None,
    };
    u16::from(lead)
        .checked_mul(157)?
        .checked_add(u16::from(column))
}

pub(super) fn windows_char(pair: [u8; 2]) -> Option<char> {
    let code = u16::from_be_bytes(pair);
    if code == 0xf9fe {
        return Some('▓');
    }
    let &(first, _, base) = BLOCKS
        .iter()
        .find(|&&(first, last, _)| (first..=last).contains(&code))?;
    let offset = position(code)?.checked_sub(position(first)?)?;
    char::from_u32(u32::from(base.checked_add(offset)?))
}

pub(super) fn windows_bytes(c: char) -> Option<[u8; 2]> {
    let scalar = match c {
        '仝' => return Some([0xc9, 0x69]), // Web Big5 uses C6DF, private in CP950.
        '▓' => return Some([0xf9, 0xfe]),
        '\u{e000}'..='\u{f848}' => u16::try_from(u32::from(c)).ok()?,
        _ => return None,
    };
    let &(first, _, base) = BLOCKS.iter().rev().find(|&&(_, _, base)| base <= scalar)?;
    let index = position(first)?.checked_add(scalar.checked_sub(base)?)?;
    let row = u8::try_from(index.checked_div(157)?).ok()?;
    let column = u8::try_from(index.checked_rem(157)?).ok()?;
    let trail = if column < 63 {
        column.checked_add(0x40)?
    } else {
        column.checked_sub(63)?.checked_add(0xa1)?
    };
    Some([row, trail])
}

// The only assignment in this part of row A3 is the euro sign.
pub(super) fn unassigned(pair: [u8; 2]) -> bool {
    matches!(pair, [0xa3, 0xc0..=0xe0 | 0xe2..=0xfe])
}
