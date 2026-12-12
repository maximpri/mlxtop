// SPDX-License-Identifier: MIT
//! Shortcut letters typed on a keyboard layout that is not Latin.
//!
//! With a Cyrillic or Greek layout active the terminal sends the letter the
//! layout prints, `в` for the key marked D, and crossterm reports only that
//! character: neither the Windows console nor most terminals pass on which
//! physical key was pressed. A shortcut is a key position, so each letter
//! here maps back to the Latin letter on the same key of a US layout.

/// The US-layout character on the key that types `letter` in the Russian,
/// Ukrainian, Belarusian or Greek layout, or `None` for any other character.
/// Case is kept, so Shift and Caps Lock act as they do on a Latin layout.
pub(crate) fn latin(letter: char) -> Option<char> {
    let lower = letter.to_lowercase().next()?;
    let mapped = position(lower)?;
    Some(if lower == letter {
        mapped
    } else {
        upper(mapped)
    })
}

fn position(letter: char) -> Option<char> {
    Some(match letter {
        // Russian ЙЦУКЕН; Ukrainian and Belarusian put і, ї, є and ў on the
        // same keys as ы, ъ, э and щ.
        'й' => 'q',
        'ц' => 'w',
        'у' => 'e',
        'к' => 'r',
        'е' => 't',
        'н' => 'y',
        'г' | 'ґ' => 'u',
        'ш' => 'i',
        'щ' | 'ў' => 'o',
        'з' => 'p',
        'х' => '[',
        'ъ' | 'ї' => ']',
        'ф' => 'a',
        'ы' | 'і' => 's',
        'в' => 'd',
        'а' => 'f',
        'п' => 'g',
        'р' => 'h',
        'о' => 'j',
        'л' => 'k',
        'д' => 'l',
        'ж' => ';',
        'э' | 'є' => '\'',
        'я' => 'z',
        'ч' => 'x',
        'с' => 'c',
        'м' => 'v',
        'и' => 'b',
        'т' => 'n',
        'ь' => 'm',
        'б' => ',',
        'ю' => '.',
        'ё' => '`',
        // Greek.
        'ς' => 'w',
        'ε' => 'e',
        'ρ' => 'r',
        'τ' => 't',
        'υ' => 'y',
        'θ' => 'u',
        'ι' => 'i',
        'ο' => 'o',
        'π' => 'p',
        'α' => 'a',
        'σ' => 's',
        'δ' => 'd',
        'φ' => 'f',
        'γ' => 'g',
        'η' => 'h',
        'ξ' => 'j',
        'κ' => 'k',
        'λ' => 'l',
        'ζ' => 'z',
        'χ' => 'x',
        'ψ' => 'c',
        'ω' => 'v',
        'β' => 'b',
        'ν' => 'n',
        'μ' => 'm',
        _ => return None,
    })
}

/// The shifted character of a US-layout key.
fn upper(key: char) -> char {
    match key {
        '[' => '{',
        ']' => '}',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '`' => '~',
        _ => key.to_ascii_uppercase(),
    }
}

#[cfg(test)]
#[path = "tests/key_layout.rs"]
mod tests;
