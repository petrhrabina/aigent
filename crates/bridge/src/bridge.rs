//! The protocol between Aigent and the bridge, the process that runs what Rust cannot. Its
//! contract is `docs/bridge-protocol.md`, with an example of each message in `fixtures/`.

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::Value;

    #[test]
    fn each_example_has_the_shape_the_contract_gives() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            let example: Value = serde_json::from_str(&text)
                .unwrap_or_else(|err| panic!("{name}: {err}"));
            let method = example["method"].as_str().unwrap();
            assert!(
                name == "error.json" || name.starts_with(&method.replace('/', ".")),
                "{name}: {method}"
            );
            assert!(example["params"].is_object(), "{name}");
            let from = example["from"].as_str().unwrap();
            assert!(["aigent", "bridge"].contains(&from), "{name}: {from}");
            let answers = ["result", "error"]
                .into_iter()
                .filter(|key| example.get(key).is_some())
                .count();
            let expected = match example["kind"].as_str() {
                Some("request") => 1,
                Some("notification") => 0,
                other => panic!("{name}: {other:?}"),
            };
            assert_eq!(answers, expected, "{name}");
        }
    }
}
