use crate::project::{normalized, without_comments};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub const SETTINGS: &str = ".luaurc";
const GAME: &str = "@game";
const RESOLVED_BY_STUDIO: [&str; 2] = ["game", "self"];

#[derive(Debug, Clone, PartialEq)]
struct Alias {
    name: String,
    folder: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InGame {
    pub name: String,
    pub path: String,
}

#[derive(Default)]
pub struct Aliases {
    seen_from: HashMap<PathBuf, Vec<Alias>>,
    pub files: Vec<PathBuf>,
}

impl Aliases {
    pub fn in_game(
        &mut self,
        file: &Path,
        game_path: impl Fn(&Path) -> Option<String>,
    ) -> Result<Vec<InGame>, String> {
        let Some(folder) = file.parent() else {
            return Ok(Vec::new());
        };
        Ok(self
            .seen_from(folder)?
            .iter()
            .filter_map(|alias| {
                Some(InGame {
                    name: alias.name.clone(),
                    path: game_path(&alias.folder)?,
                })
            })
            .collect())
    }

    fn seen_from(&mut self, folder: &Path) -> Result<&[Alias], String> {
        if !self.seen_from.contains_key(folder) {
            let mut aliases = self.set_in(folder)?;
            if let Some(parent) = folder.parent() {
                let outer: Vec<Alias> = self
                    .seen_from(parent)?
                    .iter()
                    .filter(|outer| !aliases.iter().any(|alias| same_name(alias, &outer.name)))
                    .cloned()
                    .collect();
                aliases.extend(outer);
            }
            self.seen_from.insert(folder.to_path_buf(), aliases);
        }
        Ok(&self.seen_from[folder])
    }

    fn set_in(&mut self, folder: &Path) -> Result<Vec<Alias>, String> {
        let file = folder.join(SETTINGS);
        let Ok(text) = fs::read_to_string(&file) else {
            return Ok(Vec::new());
        };
        let settings: Value = serde_json::from_str(&without_comments(&text))
            .map_err(|problem| format!("{}: {problem}", file.display()))?;
        self.files.push(file);
        let Some(Value::Object(aliases)) = settings.get("aliases") else {
            return Ok(Vec::new());
        };
        Ok(aliases
            .iter()
            .filter(|(name, _)| {
                !RESOLVED_BY_STUDIO
                    .iter()
                    .any(|built_in| built_in.eq_ignore_ascii_case(name))
            })
            .filter_map(|(name, path)| {
                Some(Alias {
                    name: name.clone(),
                    folder: normalized(&folder.join(path.as_str()?)),
                })
            })
            .collect())
    }
}

fn same_name(alias: &Alias, name: &str) -> bool {
    alias.name.eq_ignore_ascii_case(name)
}

pub fn game_path<'a>(names_below_the_place: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let names: Vec<&str> = names_below_the_place.into_iter().collect();
    let can_be_written = !names.is_empty() && names.iter().all(|name| !name.contains('/'));
    can_be_written.then(|| names.join("/"))
}

pub fn with_game_paths(source: &str, aliases: &[InGame]) -> Option<String> {
    respelled(source, aliases, |required| {
        let (name, below) = match required.strip_prefix('@')?.split_once('/') {
            Some((name, below)) => (name, Some(below)),
            None => (required.strip_prefix('@')?, None),
        };
        let alias = aliases
            .iter()
            .find(|alias| alias.name.eq_ignore_ascii_case(name))?;
        Some(match below {
            Some(below) => format!("{GAME}/{}/{below}", alias.path),
            None => format!("{GAME}/{}", alias.path),
        })
    })
}

pub fn with_aliases(source: &str, aliases: &[InGame]) -> Option<String> {
    respelled(source, aliases, |required| {
        let path = required.strip_prefix(GAME)?.strip_prefix('/')?;
        let below = |alias: &InGame| {
            let below = path.strip_prefix(alias.path.as_str())?;
            (below.is_empty() || below.starts_with('/')).then_some(below)
        };
        let mut nearest_first = aliases.iter().filter(|alias| below(alias).is_some());
        let first = nearest_first.next()?;
        let deepest = nearest_first.fold(first, |deepest, alias| {
            if alias.path.len() > deepest.path.len() {
                alias
            } else {
                deepest
            }
        });
        Some(format!("@{}{}", deepest.name, below(deepest)?))
    })
}

fn respelled(
    source: &str,
    aliases: &[InGame],
    spelled: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if aliases.is_empty() || !source.contains("require") {
        return None;
    }
    let mut respelled = String::with_capacity(source.len());
    let mut copied = 0;
    for required in required(source) {
        if let Some(spelled) = spelled(&source[required.clone()]) {
            respelled.push_str(&source[copied..required.start]);
            respelled.push_str(&spelled);
            copied = required.end;
        }
    }
    (copied > 0).then(|| {
        respelled.push_str(&source[copied..]);
        respelled
    })
}

struct Quoted {
    text: Range<usize>,
    end: usize,
    has_no_escapes: bool,
}

fn required(source: &str) -> Vec<Range<usize>> {
    const FIELD: u8 = b'.';
    const METHOD: u8 = b':';
    const WORD: u8 = b'a';
    const OTHER: u8 = b' ';

    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let mut braces_open_in_interpolations: Vec<u32> = Vec::new();
    let mut before = OTHER;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            _ if byte.is_ascii_whitespace() => at += 1,
            b'-' if bytes.get(at + 1) == Some(&b'-') => at = after_comment(bytes, at),
            b'"' | b'\'' => {
                at = quoted(bytes, at).end;
                before = OTHER;
            }
            b'[' => {
                at = after_long_bracket(bytes, at).unwrap_or(at + 1);
                before = OTHER;
            }
            b'`' => {
                at = after_interpolated_text(bytes, at + 1, &mut braces_open_in_interpolations);
                before = OTHER;
            }
            b'{' => {
                if let Some(open) = braces_open_in_interpolations.last_mut() {
                    *open += 1;
                }
                at += 1;
                before = OTHER;
            }
            b'}' => {
                if braces_open_in_interpolations.last() == Some(&0) {
                    braces_open_in_interpolations.pop();
                    at = after_interpolated_text(bytes, at + 1, &mut braces_open_in_interpolations);
                } else {
                    if let Some(open) = braces_open_in_interpolations.last_mut() {
                        *open -= 1;
                    }
                    at += 1;
                }
                before = OTHER;
            }
            b'.' => {
                let dots = bytes[at..].iter().take_while(|&&dot| dot == b'.').count();
                before = if dots == 1 { FIELD } else { OTHER };
                at += dots;
            }
            _ if is_in_a_word(byte) => {
                let end = at
                    + bytes[at..]
                        .iter()
                        .take_while(|&&byte| is_in_a_word(byte))
                        .count();
                if &bytes[at..end] == b"require" && before != FIELD && before != METHOD {
                    found.extend(argument(bytes, end));
                }
                at = end;
                before = WORD;
            }
            _ => {
                at += 1;
                before = byte;
            }
        }
    }
    found
}

fn is_in_a_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

fn argument(bytes: &[u8], after_require: usize) -> Option<Range<usize>> {
    let mut at = after_blank(bytes, after_require);
    let in_parentheses = bytes.get(at) == Some(&b'(');
    if in_parentheses {
        at = after_blank(bytes, at + 1);
    }
    if !matches!(bytes.get(at), Some(b'"' | b'\'')) {
        return None;
    }
    let quoted = quoted(bytes, at);
    let is_the_whole_argument =
        !in_parentheses || bytes.get(after_blank(bytes, quoted.end)) == Some(&b')');
    (quoted.has_no_escapes && is_the_whole_argument).then_some(quoted.text)
}

fn after_blank(bytes: &[u8], mut at: usize) -> usize {
    loop {
        match bytes.get(at) {
            Some(byte) if byte.is_ascii_whitespace() => at += 1,
            Some(b'-') if bytes.get(at + 1) == Some(&b'-') => at = after_comment(bytes, at),
            _ => return at,
        }
    }
}

fn after_comment(bytes: &[u8], at: usize) -> usize {
    after_long_bracket(bytes, at + 2).unwrap_or_else(|| {
        bytes[at..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(bytes.len(), |line_end| at + line_end)
    })
}

fn after_long_bracket(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'[') {
        return None;
    }
    let level = bytes[at + 1..]
        .iter()
        .take_while(|&&byte| byte == b'=')
        .count();
    let opened = at + 1 + level;
    if bytes.get(opened) != Some(&b'[') {
        return None;
    }
    let mut closing = vec![b']'];
    closing.extend(std::iter::repeat_n(b'=', level));
    closing.push(b']');
    Some(
        bytes[opened + 1..]
            .windows(closing.len())
            .position(|window| window == closing)
            .map_or(bytes.len(), |found| opened + 1 + found + closing.len()),
    )
}

fn quoted(bytes: &[u8], at: usize) -> Quoted {
    let quote = bytes[at];
    let mut has_no_escapes = true;
    let mut end = at + 1;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' => {
                has_no_escapes = false;
                end += 2;
            }
            b'\n' => break,
            byte if byte == quote => {
                return Quoted {
                    text: at + 1..end,
                    end: end + 1,
                    has_no_escapes,
                };
            }
            _ => end += 1,
        }
    }
    let end = end.min(bytes.len());
    Quoted {
        text: at + 1..end,
        end,
        has_no_escapes: false,
    }
}

fn after_interpolated_text(bytes: &[u8], mut at: usize, braces_open: &mut Vec<u32>) -> usize {
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'`' => return at + 1,
            b'{' => {
                braces_open.push(0);
                return at + 1;
            }
            _ => at += 1,
        }
    }
    bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::read::tests::laid_out;

    fn in_game(aliases: &[(&str, &str)]) -> Vec<InGame> {
        aliases
            .iter()
            .map(|(name, path)| InGame {
                name: name.to_string(),
                path: path.to_string(),
            })
            .collect()
    }

    const PACKAGES: [(&str, &str); 1] = [("packages", "ReplicatedStorage/Packages")];

    #[test]
    fn an_alias_becomes_the_game_path_of_its_folder_and_back() {
        let aliases = in_game(&PACKAGES);
        let in_the_file =
            "local Signal = require(\"@packages/Signal\")\nlocal all = require('@Packages')\n";
        let in_studio = "local Signal = require(\"@game/ReplicatedStorage/Packages/Signal\")\nlocal all = require('@game/ReplicatedStorage/Packages')\n";

        assert_eq!(
            with_game_paths(in_the_file, &aliases).as_deref(),
            Some(in_studio)
        );
        assert_eq!(
            with_aliases(in_studio, &aliases).as_deref(),
            Some(
                "local Signal = require(\"@packages/Signal\")\nlocal all = require('@packages')\n"
            )
        );
    }

    #[test]
    fn requires_no_alias_covers_are_left_as_they_are() {
        let aliases = in_game(&PACKAGES);

        for source in [
            "require(\"@lune/fs\")",
            "require(\"@self/Child\")",
            "require(\"@game/ReplicatedStorage/Shared\")",
            "require(\"./Sibling\")",
            "require(script.Parent.Signal)",
            "print(\"no modules here\")",
        ] {
            assert_eq!(with_game_paths(source, &aliases), None, "{source}");
        }
        for source in [
            "require(\"@game/ReplicatedStorage/PackagesOld/Signal\")",
            "require(\"@game/ServerStorage/Packages\")",
            "require(\"@packages/Signal\")",
        ] {
            assert_eq!(with_aliases(source, &aliases), None, "{source}");
        }
    }

    #[test]
    fn only_a_call_to_require_with_one_plain_string_is_respelled() {
        let aliases = in_game(&PACKAGES);

        for source in [
            "-- require(\"@packages/Signal\")",
            "--[[ require(\"@packages/Signal\") ]]",
            "--[==[\nrequire(\"@packages/Signal\")\n]==]",
            "local text = \"require('@packages/Signal')\"",
            "local text = [[require(\"@packages/Signal\")]]",
            "local text = `require(\"@packages/Signal\")`",
            "loader.require(\"@packages/Signal\")",
            "loader:require(\"@packages/Signal\")",
            "require(\"@packages/\" .. name)",
            "require(\"@packages/Sig\\110al\")",
            "prerequire(\"@packages/Signal\")",
            "local path = \"@packages/Signal\"",
        ] {
            assert_eq!(with_game_paths(source, &aliases), None, "{source}");
        }
        for (source, respelled) in [
            (
                "require \"@packages/Signal\"",
                "require \"@game/ReplicatedStorage/Packages/Signal\"",
            ),
            (
                "require --[[ the signal ]] ( '@packages/Signal' -- here\n)",
                "require --[[ the signal ]] ( '@game/ReplicatedStorage/Packages/Signal' -- here\n)",
            ),
            (
                "local both = a .. require(\"@packages/Signal\")",
                "local both = a .. require(\"@game/ReplicatedStorage/Packages/Signal\")",
            ),
            (
                "print(`{require(\"@packages/A\").name} and { { require(\"@packages/B\") } }`)",
                "print(`{require(\"@game/ReplicatedStorage/Packages/A\").name} and { { require(\"@game/ReplicatedStorage/Packages/B\") } }`)",
            ),
            (
                "local quote = '\\''; require(\"@packages/Signal\")",
                "local quote = '\\''; require(\"@game/ReplicatedStorage/Packages/Signal\")",
            ),
        ] {
            assert_eq!(
                with_game_paths(source, &aliases).as_deref(),
                Some(respelled),
                "{source}"
            );
        }
    }

    #[test]
    fn a_game_path_is_written_with_the_alias_that_reaches_deepest() {
        let aliases = in_game(&[
            ("packages", "ReplicatedStorage/Packages"),
            ("index", "ReplicatedStorage/Packages/_Index"),
            ("shared", "ReplicatedStorage"),
        ]);

        assert_eq!(
            with_aliases(
                "require(\"@game/ReplicatedStorage/Packages/_Index/Signal\")",
                &aliases
            )
            .as_deref(),
            Some("require(\"@index/Signal\")")
        );
        assert_eq!(
            with_aliases("require(\"@game/ReplicatedStorage/Maths\")", &aliases).as_deref(),
            Some("require(\"@shared/Maths\")")
        );
    }

    #[test]
    fn a_game_path_is_only_written_when_every_name_can_be() {
        assert_eq!(
            game_path(["ReplicatedStorage", "Packages"]).as_deref(),
            Some("ReplicatedStorage/Packages")
        );
        assert_eq!(game_path(["ReplicatedStorage", "a/b"]), None);
        assert_eq!(game_path([]), None);
    }

    #[test]
    fn a_file_sees_the_nearest_setting_of_each_alias() {
        let folder = laid_out(&[
            (
                ".luaurc",
                br#"{
                    // what the whole project sees
                    "aliases": { "packages": "./Packages/", "lune": "/elsewhere/lune", "game": "./src" }
                }"#,
            ),
            (
                "Packages/_Index/signal/.luaurc",
                br#"{ "aliases": { "Packages": "./", "tests": "../../../tests" } }"#,
            ),
        ]);
        let root = folder.path();
        let mut aliases = Aliases::default();
        let named = |aliases: Vec<InGame>| -> Vec<(String, String)> {
            aliases
                .into_iter()
                .map(|alias| (alias.name, alias.path))
                .collect()
        };
        let below_the_root = |folder: &Path| {
            Some(
                folder
                    .strip_prefix(root)
                    .ok()?
                    .to_string_lossy()
                    .into_owned(),
            )
        };

        let from_the_package = aliases
            .in_game(
                &root.join("Packages/_Index/signal/lib/init.luau"),
                below_the_root,
            )
            .unwrap();
        let from_the_game = aliases
            .in_game(&root.join("src/Maths.luau"), below_the_root)
            .unwrap();

        assert_eq!(
            named(from_the_package),
            [
                ("Packages".to_string(), "Packages/_Index/signal".to_string()),
                ("tests".to_string(), "tests".to_string()),
            ]
        );
        assert_eq!(
            named(from_the_game),
            [("packages".to_string(), "Packages".to_string())]
        );
        assert_eq!(
            aliases.files,
            [
                root.join("Packages/_Index/signal/.luaurc"),
                root.join(".luaurc")
            ]
        );
    }

    #[test]
    fn a_settings_file_that_cannot_be_read_is_an_error_that_names_it() {
        let folder = laid_out(&[(".luaurc", b"{ \"aliases\": ")]);
        let mut aliases = Aliases::default();

        let problem = aliases
            .in_game(&folder.path().join("Maths.luau"), |_| None)
            .err()
            .unwrap();

        assert!(problem.starts_with(&format!("{}: ", folder.path().join(".luaurc").display())));
    }
}
