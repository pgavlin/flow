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

pub(super) fn build(root: &Path, dev: bool) -> Result<(), Failure> {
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
    fs::copy(
        root.join("examples/reader/index.html"),
        root.join(OUTPUT).join("index.html"),
    )
    .map_err(|error| Failure {
        code: 1,
        message: format!("could not copy reader HTML: {error}"),
    })?;
    eprintln!("\nServe with: python3 -m http.server 8080 --directory {OUTPUT}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
