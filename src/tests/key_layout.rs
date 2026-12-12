// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn cyrillic_letters_map_to_the_latin_key_they_share() {
    // The shortcuts of the help screen, typed on a Ukrainian layout.
    for (typed, key) in [
        ('в', 'd'),
        ('й', 'q'),
        ('ч', 'x'),
        ('д', 'l'),
        ('ф', 'a'),
        ('и', 'b'),
        ('г', 'u'),
        ('з', 'p'),
        ('к', 'r'),
        ('е', 't'),
        ('о', 'j'),
        ('щ', 'o'),
        ('і', 's'),
        ('ї', ']'),
        ('є', '\''),
    ] {
        assert_eq!(latin(typed), Some(key), "{typed}");
    }
    // Russian and Belarusian letters on the same keys.
    assert_eq!(latin('ы'), Some('s'));
    assert_eq!(latin('ъ'), Some(']'));
    assert_eq!(latin('ў'), Some('o'));
}

#[test]
fn shift_and_caps_lock_keep_their_case() {
    assert_eq!(latin('Ч'), Some('X'));
    assert_eq!(latin('Д'), Some('L'));
    assert_eq!(latin('Й'), Some('Q'));
    assert_eq!(latin('Х'), Some('{'));
    assert_eq!(latin('Ї'), Some('}'));
    assert_eq!(latin('Δ'), Some('D'));
}

#[test]
fn greek_letters_map_too() {
    assert_eq!(latin('δ'), Some('d'));
    assert_eq!(latin('χ'), Some('x'));
    assert_eq!(latin('ς'), Some('w'));
    assert_eq!(latin('μ'), Some('m'));
}

#[test]
fn latin_letters_digits_and_other_scripts_are_left_alone() {
    for typed in ['d', 'Q', '1', '?', ' ', 'ü', 'é', 'ß', 'ש', '中'] {
        assert_eq!(latin(typed), None, "{typed}");
    }
}
