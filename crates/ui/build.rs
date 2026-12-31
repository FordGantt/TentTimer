use std::{collections::BTreeMap, env, fs, path::PathBuf};
fn main() {
    let path = PathBuf::from("../../assets/locales");
    println!("cargo:rerun-if-changed={}", path.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut packs = String::new();
    let mut paths: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    let mut keys = None;
    for p in paths {
        if !p.extension().is_some_and(|v| v == "json") {
            continue;
        }
        let code = p.file_stem().unwrap().to_str().unwrap();
        let catalog: BTreeMap<String, String> =
            serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert!(
            catalog.values().all(|s| !s.trim().is_empty()),
            "{code} contains an empty translation"
        );
        let names: Vec<_> = catalog.keys().cloned().collect();
        assert_eq!(
            keys.get_or_insert_with(|| names.clone()),
            &names,
            "{code} keys differ"
        );
        let compact = serde_json::to_vec(&catalog).unwrap();
        let bytes = miniz_oxide::deflate::compress_to_vec(&compact, 8);
        fs::write(out.join(format!("{code}.z")), bytes).unwrap();
        packs.push_str(&format!("(\"{code}\",include_bytes!(\"{code}.z\")),\n"));
    }
    fs::write(out.join("language_packs.rs"), format!("&[{packs}]")).unwrap();
}
