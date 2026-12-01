//! Browser-demo assembly, kept out of engine build scripts and dependencies.
use super::{Check, Failure, Tool};
use std::{env, fs, path::Path, process::Command};

const BINDGEN_VERSION: &str = "0.2.129";
const INSTALL: &str = "cargo install --locked wasm-bindgen-cli --version 0.2.129";
const OUTPUT: &str = "examples/reader/target/web";

fn verify_version(version: &str) -> Result<(), Failure> {
    if version.trim() == format!("wasm-bindgen {BINDGEN_VERSION}") {
        return Ok(());
    }
    Err(Failure {
        code: 1,
        message: format!(
            "expected wasm-bindgen {BINDGEN_VERSION}, found {version:?}\nInstall: {INSTALL}"
        ),
    })
}

fn plan(dev: bool) -> [Check; 2] {
    let profile = if dev { "dev" } else { "release" };
    let artifact = if dev { "debug" } else { "release" };
    [
        Check::new(
            "Build browser reader",
            Tool::Cargo,
            &[
                "build",
                "--locked",
                "--manifest-path",
                "examples/reader/Cargo.toml",
                "--lib",
                "--target",
                "wasm32-unknown-unknown",
                "--profile",
                profile,
                // A dedicated target directory makes output independent of the
                // caller's CARGO_TARGET_DIR and keeps the documented serve path fixed.
                "--target-dir",
                "examples/reader/target",
            ],
        ),
        Check::new(
            "Generate browser bindings",
            Tool::WasmBindgen,
            &[
                "--target",
                "web",
                "--out-dir",
                "examples/reader/target/web/pkg",
                &format!(
                    "examples/reader/target/wasm32-unknown-unknown/{artifact}/flow_demo_reader.wasm"
                ),
            ],
        ),
    ]
}

fn unresolved_imports(bindings: &str) -> Result<(), Failure> {
    if bindings.lines().any(|line| {
        let line = line.trim();
        line.starts_with("import ")
            && (line.contains("from \"env\"") || line.contains("from 'env'"))
    }) {
        return Err(Failure {
            code: 1,
            message: "browser bindings contain unresolved native WASM imports from `env`; \
use a WASM-capable C compiler and LLVM archiver (CC_wasm32_unknown_unknown \
and AR_wasm32_unknown_unknown), then rebuild"
                .into(),
        });
    }
    Ok(())
}

fn archiver_overridden(mut present: impl FnMut(&str) -> bool) -> bool {
    [
        "AR_wasm32-unknown-unknown",
        "AR_wasm32_unknown_unknown",
        "TARGET_AR",
        "AR",
    ]
    .into_iter()
    .any(&mut present)
}

fn configure_archiver(command: &mut Command) -> Result<(), Failure> {
    if !cfg!(target_os = "macos") || archiver_overridden(|name| env::var_os(name).is_some()) {
        return Ok(());
    }
    // Apple's ar/ranlib can succeed while dropping WASM members. Prefer LLVM,
    // including Homebrew's keg-only installations that are not normally on PATH.
    for candidate in [
        "llvm-ar",
        "/opt/homebrew/opt/llvm/bin/llvm-ar",
        "/usr/local/opt/llvm/bin/llvm-ar",
    ] {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
        {
            command.env("AR_wasm32_unknown_unknown", candidate);
            return Ok(());
        }
    }
    Err(Failure {
        code: 1,
        message: "a WASM-capable LLVM archiver is required on macOS; install LLVM \
with `brew install llvm` or set AR_wasm32_unknown_unknown to llvm-ar"
            .into(),
    })
}

pub(super) fn build(root: &Path, dev: bool, telemetry: bool) -> Result<(), Failure> {
    let version = Command::new(Tool::WasmBindgen.executable())
        .arg("--version")
        .output()
        .map_err(|error| Failure {
            code: 1,
            message: format!("could not run wasm-bindgen: {error}\nInstall: {INSTALL}"),
        })?;
    if !version.status.success() {
        return Err(Failure {
            code: 1,
            message: format!(
                "wasm-bindgen --version failed: {}",
                String::from_utf8_lossy(&version.stderr)
            ),
        });
    }
    verify_version(&String::from_utf8_lossy(&version.stdout))?;
    let [compile, bindgen] = plan(dev);
    eprintln!("\n==> {}", compile.label);
    let mut command = Command::new(compile.tool.executable());
    command.current_dir(root).args(&compile.args);
    if telemetry {
        command.args(["--features", "telemetry"]);
    }
    configure_archiver(&mut command)?;
    super::run_command(&mut command, compile.label)?;
    fs::create_dir_all(root.join(OUTPUT).join("pkg")).map_err(|error| Failure {
        code: 1,
        message: format!("could not create web output directory: {error}"),
    })?;
    bindgen.run(root)?;
    let bindings =
        fs::read_to_string(root.join(OUTPUT).join("pkg/flow_demo_reader.js")).map_err(|error| {
            Failure {
                code: 1,
                message: format!("could not inspect browser bindings: {error}"),
            }
        })?;
    unresolved_imports(&bindings)?;
    publish_assets(root, &bindings).map_err(|error| Failure {
        code: 1,
        message: format!("could not publish reader assets: {error}"),
    })?;
    eprintln!("\nServe with: python3 examples/reader/serve.py");
    Ok(())
}

// A cache key, not an authenticity/security hash. Include bindings, WASM, and
// scroll policy so each entry page refers to one immutable frontend asset set.
const SCROLL_SYNC: &str = include_str!("../../../examples/reader/scroll-sync.mjs");

fn asset_version(bindings: &str, wasm: &[u8], scroll_sync: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bindings.hash(&mut hash);
    wasm.hash(&mut hash);
    scroll_sync.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

fn publish_assets(root: &std::path::Path, bindings: &str) -> std::io::Result<()> {
    let output = root.join(OUTPUT);
    let wasm = fs::read(output.join("pkg/flow_demo_reader_bg.wasm"))?;
    let version = asset_version(bindings, &wasm, SCROLL_SYNC);
    let assets = output.join("pkg").join(&version);
    fs::create_dir_all(&assets)?;
    fs::write(assets.join("flow_demo_reader.js"), bindings)?;
    fs::write(assets.join("flow_demo_reader_bg.wasm"), wasm)?;
    // The browser embeds this source as a data URI in its demo document, so
    // loading/inspection use the engine's normal SVG resource path, not the DOM.
    fs::write(
        output.join("svg-demo.svg"),
        include_bytes!("../../../crates/flow_document/tests/fixtures/svg/static-profile.svg"),
    )?;
    fs::write(assets.join("scroll-sync.mjs"), SCROLL_SYNC)?;
    // Keep previous versions for cached pages/open tabs. Only switch the entry
    // page after the matching asset set exists; writing also refreshes Last-Modified.
    let html = fs::read_to_string(root.join("examples/reader/index.html"))?
        .replace("__FLOW_WEB_BUILD__", &version);
    let staged = output.join("index.html.tmp");
    fs::write(&staged, html)?;
    fs::rename(staged, output.join("index.html"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_version_covers_bindings_wasm_and_scroll_policy() {
        let first = asset_version("debug", b"wasm", SCROLL_SYNC);
        assert_eq!(first, asset_version("debug", b"wasm", SCROLL_SYNC));
        assert_ne!(first, asset_version("release", b"wasm", SCROLL_SYNC));
        assert_ne!(first, asset_version("debug", b"other wasm", SCROLL_SYNC));
        assert_ne!(first, asset_version("debug", b"wasm", "changed policy"));
    }

    #[test]
    fn publishing_keeps_old_asset_sets_and_switches_the_entry_page() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("flow-web-publish-{}-{nonce}", std::process::id()));
        let output = root.join(OUTPUT);
        fs::create_dir_all(output.join("pkg")).unwrap();
        fs::write(
            root.join("examples/reader/index.html"),
            include_str!("../../../examples/reader/index.html"),
        )
        .unwrap();
        fs::write(output.join("pkg/flow_demo_reader_bg.wasm"), b"one").unwrap();
        publish_assets(&root, "first bindings").unwrap();
        let first = asset_version("first bindings", b"one", SCROLL_SYNC);
        fs::write(output.join("pkg/flow_demo_reader_bg.wasm"), b"two").unwrap();
        publish_assets(&root, "second bindings").unwrap();
        let second = asset_version("second bindings", b"two", SCROLL_SYNC);
        let html = fs::read_to_string(output.join("index.html")).unwrap();
        assert!(html.contains(&second));
        assert!(!html.contains(&first));
        assert!(!html.contains("__FLOW_WEB_BUILD__"));
        assert!(html.contains(&format!("./pkg/{second}/scroll-sync.mjs")));
        assert_eq!(
            fs::read_to_string(output.join("pkg").join(&first).join("scroll-sync.mjs")).unwrap(),
            SCROLL_SYNC
        );
        assert_eq!(
            fs::read_to_string(output.join("pkg").join(&second).join("scroll-sync.mjs")).unwrap(),
            include_str!("../../../examples/reader/scroll-sync.mjs"),
        );
        assert_eq!(
            fs::read(output.join("svg-demo.svg")).unwrap(),
            include_bytes!("../../../crates/flow_document/tests/fixtures/svg/static-profile.svg"),
        );
        assert_eq!(
            fs::read(
                output
                    .join("pkg")
                    .join(first)
                    .join("flow_demo_reader_bg.wasm")
            )
            .unwrap(),
            b"one"
        );
        assert_eq!(
            fs::read_to_string(output.join("pkg").join(second).join("flow_demo_reader.js"))
                .unwrap(),
            "second bindings"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_unresolved_native_imports() {
        for bindings in [
            "import * as import1 from \"env\"",
            "import { missing } from 'env';",
        ] {
            let error = unresolved_imports(bindings).unwrap_err();
            assert_eq!(error.code, 1);
            assert!(error.message.contains("AR_wasm32_unknown_unknown"));
        }
        unresolved_imports("import { x } from './module.js';\n// environment").unwrap();
        unresolved_imports("").unwrap();
    }

    #[test]
    fn respects_archiver_override_precedence() {
        assert!(!archiver_overridden(|_| false));
        for name in [
            "AR_wasm32-unknown-unknown",
            "AR_wasm32_unknown_unknown",
            "TARGET_AR",
            "AR",
        ] {
            assert!(archiver_overridden(|key| key == name));
        }
        assert!(!archiver_overridden(|key| key == "CC"));
    }

    #[test]
    fn cli_version_matches_the_pinned_reader_dependency() {
        assert!(
            include_str!("../../../examples/reader/Cargo.toml")
                .contains(&format!("wasm-bindgen = \"={BINDGEN_VERSION}\""))
        );
        verify_version(&format!("wasm-bindgen {BINDGEN_VERSION}\n")).unwrap();
        assert!(INSTALL.ends_with(BINDGEN_VERSION));
        assert_eq!(verify_version("wasm-bindgen 0.0.0").unwrap_err().code, 1);
        assert!(verify_version("unexpected output").is_err());
    }
    #[test]
    fn profiles_and_artifacts_match_without_shell_commands() {
        for (dev, profile, artifact) in [(false, "release", "release"), (true, "dev", "debug")] {
            let [compile, bindgen] = plan(dev);
            assert_eq!(compile.tool, Tool::Cargo);
            assert!(
                compile
                    .args
                    .windows(2)
                    .any(|pair| pair == ["--profile", profile])
            );
            assert_eq!(bindgen.tool, Tool::WasmBindgen);
            assert_eq!(
                bindgen.args.last().unwrap(),
                &format!(
                    "examples/reader/target/wasm32-unknown-unknown/{artifact}/flow_demo_reader.wasm"
                )
                .as_str()
            );
            assert!(
                compile
                    .args
                    .windows(2)
                    .any(|pair| pair == ["--target-dir", "examples/reader/target"])
            );
        }
    }
}
