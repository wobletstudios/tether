const REFUSED_BY_AN_OS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
const STAND_IN: char = '_';
const NUMBERED: char = '~';

const RESERVED_ON_WINDOWS: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const READ_AS_A_RULE: [&str; 8] = [
    ".server", ".client", ".plugin", ".local", ".legacy", ".meta", ".model", ".project",
];
const INIT: &str = "init";

pub fn stem(name: &str) -> String {
    let mut stem: String = name
        .chars()
        .map(|character| {
            if REFUSED_BY_AN_OS.contains(&character) || character.is_control() {
                STAND_IN
            } else {
                character
            }
        })
        .collect();

    let reads_as_a_rule = READ_AS_A_RULE.iter().any(|rule| stem.ends_with(rule));
    if reads_as_a_rule || stem == INIT || stem.starts_with("init.") || stem.starts_with('.') {
        stem = stem.replace('.', "_");
    }
    if stem.contains(NUMBERED) {
        stem = stem.replace(NUMBERED, "_");
    }
    let bare = stem.split('.').next().unwrap_or_default();
    let reserved = RESERVED_ON_WINDOWS
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(bare));
    if reserved || stem.is_empty() || stem == INIT || stem.ends_with(['.', ' ']) {
        stem.push(STAND_IN);
    }
    stem
}

pub fn among(stem: &str, taken: &[String]) -> String {
    let is_taken = |candidate: &str| {
        taken
            .iter()
            .any(|other| other.eq_ignore_ascii_case(candidate))
    };
    if !is_taken(stem) {
        return stem.to_string();
    }
    (2..)
        .map(|number| format!("{stem}{NUMBERED}{number}"))
        .find(|candidate| !is_taken(candidate))
        .unwrap_or_default()
}

pub fn unnumbered(stem: &str) -> &str {
    match stem.rsplit_once(NUMBERED) {
        Some((before, number))
            if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            before
        }
        _ => stem,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_name_is_its_own_stem() {
        assert_eq!(stem("Cannon"), "Cannon");
        assert_eq!(stem("Tower v2.1"), "Tower v2.1");
        assert_eq!(stem("日本語"), "日本語");
    }

    #[test]
    fn what_an_os_refuses_is_replaced() {
        assert_eq!(stem("a/b"), "a_b");
        assert_eq!(stem("why?"), "why_");
        assert_eq!(stem("tab\there"), "tab_here");
        assert_eq!(stem("CON"), "CON_");
        assert_eq!(stem("con.txt"), "con.txt_");
        assert_eq!(stem("ends."), "ends._");
        assert_eq!(stem(""), "_");
    }

    #[test]
    fn a_name_that_would_read_as_a_rule_is_replaced() {
        assert_eq!(stem("Foo.server"), "Foo_server");
        assert_eq!(stem("init"), "init_");
        assert_eq!(stem("init.client"), "init_client");
        assert_eq!(stem(".hidden"), "_hidden");
        assert_eq!(stem("Part~2"), "Part_2");
    }

    #[test]
    fn a_stem_already_taken_is_numbered_whatever_its_case() {
        let taken = ["Part".to_string(), "part~2".to_string()];

        assert_eq!(among("Door", &taken), "Door");
        assert_eq!(among("part", &taken), "part~3");
    }

    #[test]
    fn the_number_comes_back_off() {
        assert_eq!(unnumbered("Part~2"), "Part");
        assert_eq!(unnumbered("Part"), "Part");
        assert_eq!(unnumbered("Part~"), "Part~");
        assert_eq!(unnumbered("Part~two"), "Part~two");
    }
}
