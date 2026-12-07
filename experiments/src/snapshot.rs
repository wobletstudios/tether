//! Assembles the services' children a Studio window stored into one place file.

use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::fs;

/// Builds a place from a model file of the services' children, stored in order, and a count
/// for each service, written `Service=count`, that says how many of those children are its.
pub fn run(arguments: &[String]) -> Result<(), String> {
    let [model, place, counts @ ..] = arguments else {
        return Err(
            "usage: harness snapshot <model.rbxm> <place.rbxl> <Service=count>...".to_string(),
        );
    };
    let bytes = fs::read(model).map_err(|error| format!("{model}: {error}"))?;
    let mut stored =
        rbx_binary::from_reader(bytes.as_slice()).map_err(|error| format!("{model}: {error}"))?;
    let mut roots = stored.root().children().to_vec().into_iter();
    let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
    for count in counts {
        let (class, count) = count
            .split_once('=')
            .and_then(|(class, count)| Some((class, count.parse::<usize>().ok()?)))
            .ok_or_else(|| format!("{count} is not Service=count"))?;
        let root = dom.root_ref();
        let service = dom.insert(root, InstanceBuilder::new(class).with_name(class));
        for child in roots.by_ref().take(count) {
            stored.transfer(child, &mut dom, service);
        }
    }
    if roots.next().is_some() {
        return Err("the model holds more children than the counts say".to_string());
    }
    let services = dom.root().children().to_vec();
    let mut bytes = Vec::new();
    rbx_binary::to_writer(&mut bytes, &dom, &services).map_err(|error| error.to_string())?;
    fs::write(place, bytes).map_err(|error| format!("{place}: {error}"))?;
    println!("{place}: {} services", services.len());
    Ok(())
}
