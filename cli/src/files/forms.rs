pub mod json_model;
pub mod json_module;
pub mod meta;
pub mod model;
pub mod script;
pub mod text;

use script::Script;
use std::path::{Path, PathBuf};

pub const INIT: &str = "init";
pub const KEPT_EMPTY: &str = ".gitkeep";
pub const PROJECT_ENDING: &str = ".project.json";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    Project,
    Directory,
    Script(Script),
    Model,
    JsonModel,
    Json,
    Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub form: Form,
    pub path: PathBuf,
    pub init: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Script(Script),
    Model,
    JsonModel,
    Json,
    Text,
    Project,
    Meta,
}

impl Kind {
    pub fn is_init(self) -> bool {
        matches!(self, Kind::Script(_) | Kind::Model)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub stem: String,
    pub kind: Kind,
}

const ENDINGS: [(&str, Kind); 19] = [
    (".server.luau", Kind::Script(Script::Server)),
    (".server.lua", Kind::Script(Script::Server)),
    (".client.luau", Kind::Script(Script::Client)),
    (".client.lua", Kind::Script(Script::Client)),
    (".plugin.luau", Kind::Script(Script::Plugin)),
    (".plugin.lua", Kind::Script(Script::Plugin)),
    (".local.luau", Kind::Script(Script::Local)),
    (".local.lua", Kind::Script(Script::Local)),
    (".legacy.luau", Kind::Script(Script::Legacy)),
    (".legacy.lua", Kind::Script(Script::Legacy)),
    (".luau", Kind::Script(Script::Module)),
    (".lua", Kind::Script(Script::Module)),
    (".meta.json", Kind::Meta),
    (PROJECT_ENDING, Kind::Project),
    (json_model::ENDING, Kind::JsonModel),
    (json_module::ENDING, Kind::Json),
    (".rbxm", Kind::Model),
    (text::ENDING, Kind::Text),
    (".gitkeep", Kind::Meta),
];

pub fn named(file_name: &str) -> Option<Named> {
    if file_name == KEPT_EMPTY {
        return None;
    }
    ENDINGS.iter().find_map(|&(ending, kind)| {
        let stem = file_name.strip_suffix(ending)?;
        (!stem.is_empty()).then(|| Named {
            stem: stem.to_string(),
            kind,
        })
    })
}

impl Form {
    pub fn init(self) -> Option<String> {
        let ending = match self {
            Form::Script(script) => script.ending(),
            Form::Model => model::ENDING,
            Form::Project | Form::Directory | Form::JsonModel | Form::Json | Form::Text => {
                return None;
            }
        };
        Some(format!("{INIT}{ending}"))
    }
}

impl Source {
    pub fn meta(&self) -> PathBuf {
        if self.folder().is_some() {
            return self.path.join(format!("{INIT}{}", meta::ENDING));
        }
        let stem = self
            .path
            .file_name()
            .and_then(|name| named(&name.to_string_lossy()))
            .map(|named| named.stem)
            .unwrap_or_default();
        self.path.with_file_name(format!("{stem}{}", meta::ENDING))
    }

    pub fn file(&self) -> Option<PathBuf> {
        match (self.form, &self.init) {
            (Form::Project | Form::Directory, _) => None,
            (_, None) => Some(self.path.clone()),
            (_, Some(init)) => Some(self.path.join(init)),
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        (self.init.is_some() || self.form == Form::Directory).then_some(self.path.as_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_gives_its_stem_and_kind() {
        let named = |file_name: &str| named(file_name).map(|named| (named.stem, named.kind));

        assert_eq!(
            named("Cannon.server.luau"),
            Some(("Cannon".to_string(), Kind::Script(Script::Server)))
        );
        assert_eq!(
            named("Cannon.luau"),
            Some(("Cannon".to_string(), Kind::Script(Script::Module)))
        );
        assert_eq!(
            named("a.b.lua"),
            Some(("a.b".to_string(), Kind::Script(Script::Module)))
        );
        assert_eq!(
            named("Cannon.rbxm"),
            Some(("Cannon".to_string(), Kind::Model))
        );
        assert_eq!(
            named("init.meta.json"),
            Some(("init".to_string(), Kind::Meta))
        );
        assert_eq!(named("Flags.json"), Some(("Flags".to_string(), Kind::Json)));
        assert_eq!(named("Codes.txt"), Some(("Codes".to_string(), Kind::Text)));
        assert_eq!(
            named("default.project.json"),
            Some(("default".to_string(), Kind::Project))
        );
        assert_eq!(
            named("Car.model.json"),
            Some(("Car".to_string(), Kind::JsonModel))
        );
        assert_eq!(named("README.md"), None);
        assert_eq!(named(".gitkeep"), None);
        assert_eq!(named(".luau"), None);
    }

    #[test]
    fn a_source_knows_where_its_files_are() {
        let script = |init: Option<&str>, path: &str| Source {
            form: Form::Script(Script::Server),
            path: PathBuf::from(path),
            init: init.map(str::to_string),
        };
        let alone = script(None, "src/Run.server.luau");
        let nested = script(Some("init.server.lua"), "src/Run");

        assert_eq!(alone.meta(), Path::new("src/Run.meta.json"));
        assert_eq!(alone.file(), Some(PathBuf::from("src/Run.server.luau")));
        assert_eq!(alone.folder(), None);
        assert_eq!(nested.meta(), Path::new("src/Run/init.meta.json"));
        assert_eq!(
            nested.file(),
            Some(PathBuf::from("src/Run/init.server.lua"))
        );
        assert_eq!(nested.folder(), Some(Path::new("src/Run")));
        assert_eq!(nested.form.init(), Some("init.server.luau".to_string()));
    }
}
