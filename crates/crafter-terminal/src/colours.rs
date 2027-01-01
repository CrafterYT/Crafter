use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

const INK: u32 = 0xE9DFE3;
const PAPER: u32 = 0x120D10;

const NAMED: [u32; 16] = [
    0x33262C, 0xFF6B4A, 0x34D399, 0xFBBF24, 0x7AA2F7, 0xD787D7, 0x5CC8D7, 0xD5C8CD, //
    0x7C6B72, 0xFF8F75, 0x6EE7B7, 0xFCD34D, 0xA5C0FA, 0xE5A8E5, 0x8ADCE7, 0xFFFFFF,
];

/// A colour by its number, unless the program has changed it.
pub fn by_index(index: usize, changed: &Colors) -> u32 {
    if index < 269
        && let Some(rgb) = changed[index]
    {
        return pack(rgb);
    }
    let level = |step: usize| if step == 0 { 0 } else { 55 + 40 * step as u32 };
    match index {
        0..16 => NAMED[index],
        16..232 => {
            let cube = index - 16;
            level(cube / 36) << 16 | level(cube / 6 % 6) << 8 | level(cube % 6)
        }
        232..256 => (8 + 10 * (index as u32 - 232)) * 0x01_01_01,
        i if i == NamedColor::Background as usize => PAPER,
        i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
            dim(NAMED[i - NamedColor::DimBlack as usize])
        }
        i if i == NamedColor::DimForeground as usize => dim(INK),
        _ => INK,
    }
}

pub fn pack(rgb: Rgb) -> u32 {
    u32::from(rgb.r) << 16 | u32::from(rgb.g) << 8 | u32::from(rgb.b)
}

pub fn unpack(colour: u32) -> Rgb {
    let [_, r, g, b] = colour.to_be_bytes();
    Rgb { r, g, b }
}

pub fn dim(colour: u32) -> u32 {
    let [_, r, g, b] = colour
        .to_be_bytes()
        .map(|part| (u32::from(part) * 2 / 3) as u8);
    u32::from_be_bytes([0, r, g, b])
}

pub fn resolve(colour: Color, changed: &Colors) -> u32 {
    match colour {
        Color::Spec(rgb) => pack(rgb),
        Color::Indexed(index) => by_index(index.into(), changed),
        Color::Named(name) => by_index(name as usize, changed),
    }
}
