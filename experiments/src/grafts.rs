use crate::splice::{self, Graft};
use crate::store;
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::fs;
use std::path::Path;
use std::time::Instant;

const FOLDER: &str = "out/splice";

const HOLDER: &str = "Spliced";

pub fn put(name: &str, bytes: &[u8]) -> Result<String, String> {
    store::put(Path::new(FOLDER), name, bytes)?;
    splice::describe(bytes)
}

pub fn get(name: &str) -> Result<Vec<u8>, String> {
    store::get(Path::new(FOLDER), name)
}

pub fn names() -> Result<Vec<String>, String> {
    let entries = fs::read_dir(FOLDER).map_err(|error| format!("{FOLDER}: {error}"))?;
    let mut names: Vec<String> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let stored = path
                .extension()
                .is_some_and(|extension| extension == "rbxm");
            stored.then(|| path.file_stem()?.to_str().map(str::to_string))?
        })
        .collect();
    names.sort();
    Ok(names)
}

pub fn model(query: &str) -> Result<Vec<u8>, String> {
    let mut grafts = Vec::new();
    for word in query.split('&').filter(|word| !word.is_empty()) {
        let (word, copies) = match word.split_once('*') {
            Some((word, copies)) => {
                let copies: usize = copies
                    .parse()
                    .map_err(|_| format!("{copies} is not a number of copies"))?;
                (word, Some(copies))
            }
            None => (word, None),
        };
        let (stored, name) = word.split_once('=').unwrap_or((word, word));
        let bytes = get(stored)?;
        let names: Vec<String> = match copies {
            Some(copies) => (1..=copies).map(|copy| format!("{name}{copy}")).collect(),
            None => vec![name.to_string()],
        };
        grafts.extend(names.into_iter().map(|name| Graft {
            under: vec![HOLDER.to_string()],
            name,
            bytes: bytes.clone(),
        }));
    }

    let holder = WeakDom::new(InstanceBuilder::new("Folder").with_name(HOLDER));
    let mut base = Vec::new();
    rbx_binary::to_writer(&mut base, &holder, &[holder.root_ref()])
        .map_err(|error| error.to_string())?;

    let started = Instant::now();
    let spliced = splice::splice(&base, &grafts)?;
    eprintln!(
        "spliced {} files into {} bytes in {:.1} ms",
        grafts.len(),
        spliced.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    Ok(spliced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_names_the_stored_file_the_name_it_takes_and_how_many_copies() {
        let model = WeakDom::new(InstanceBuilder::new("Model").with_name("Stored"));
        let mut bytes = Vec::new();
        rbx_binary::to_writer(&mut bytes, &model, &[model.root_ref()]).unwrap();
        put("graftsTest", &bytes).unwrap();

        let spliced = model_named("graftsTest&graftsTest=Other&graftsTest=Copy*2");
        fs::remove_file(Path::new(FOLDER).join("graftsTest.rbxm")).unwrap();

        assert_eq!(spliced, ["graftsTest", "Other", "Copy1", "Copy2"]);
    }

    fn model_named(query: &str) -> Vec<String> {
        let dom = rbx_binary::from_reader(model(query).unwrap().as_slice()).unwrap();
        let holder = dom.get_by_ref(dom.root().children()[0]).unwrap();
        holder
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap().name.clone())
            .collect()
    }
}
