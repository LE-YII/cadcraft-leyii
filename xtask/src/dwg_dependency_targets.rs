//! Test builds must not reintroduce the DWG decoder on targets where the bridge excludes it.

#[test]
fn dwg_test_dependency_matches_the_shared_bridge_targets() {
    let metadata = crate::metadata().expect("read workspace dependency metadata");
    let packages = metadata["packages"].as_array().expect("workspace packages");
    let dependency = |name: &str| {
        let package = packages.iter().find(|p| p["name"] == name).expect("workspace crate");
        package["dependencies"].as_array().expect("crate dependencies").iter().find(|d| d["name"] == "acadrust").expect("DWG decoder dependency")
    };
    let tests = dependency("cadcraft-io");
    assert_eq!(tests["kind"], "dev", "the IO crate only inspects acadrust output in tests");
    assert_eq!(
        tests["target"], "cfg(not(any(target_arch = \"wasm32\", all(target_os = \"freebsd\", target_arch = \"aarch64\"))))",
        "--all-targets must not add acadrust where the shared DWG bridge excludes it"
    );
    assert_eq!(
        tests["source"], "git+https://github.com/storytold/acadrust.git?rev=468b9d8e317755209020d5d3f2f1c8a76210c47f",
        "tests inspect output from the decoder craft-dwg uses: the storytold/acadrust fork at 0.6.9"
    );
}
