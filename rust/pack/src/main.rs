//! Tests and builds everything: `cargo run --release -p nuri-pack` in the `rust` folder.
//!
//! The compiled UI becomes the few flat files in `web`; the `.js` ones are the generated
//! loader a browser needs to start WebAssembly. The server then takes them all in.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use wasm_bindgen_cli_support::Bindgen;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

const WASM: &str = "wasm32-unknown-unknown";

const IMPORT: &str = " from './snippets/";

/// Moves each imported snippet next to the loader as `nuri-0.js`, `nuri-1.js`, ...
/// Returns the new loader and the snippet paths in that order.
fn flatten(loader: &str) -> (String, Vec<String>) {
    let mut found = Vec::new();
    let mut out = String::with_capacity(loader.len());
    let mut rest = loader;
    while let Some((before, after)) = rest.split_once(IMPORT) {
        let Some((path, tail)) = after.split_once('\'') else {
            break;
        };
        out.push_str(before);
        out.push_str(&format!(" from './nuri-{}.js'", found.len()));
        found.push(path.to_string());
        rest = tail;
    }
    out.push_str(rest);
    (out, found)
}

fn pack(input: &Path, out: &Path) -> Result<()> {
    Bindgen::new()
        .input_path(input)
        .out_name("nuri")
        .web(true)
        .map_err(|e| format!("{e:?}"))?
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .generate(out)
        .map_err(|e| format!("{e:?}"))?;
    let loader = out.join("nuri.js");
    let (text, snippets) = flatten(&std::fs::read_to_string(&loader)?);
    for (i, path) in snippets.iter().enumerate() {
        let body = std::fs::read_to_string(out.join("snippets").join(path))?;
        if body.contains("from \"./") || body.contains("from './") {
            return Err(format!("{path} imports another file; flatten that too").into());
        }
        std::fs::write(out.join(format!("nuri-{i}.js")), body)?;
    }
    std::fs::write(loader, text)?;
    Ok(())
}

/// The `bin` folder of a toolchain that can compile for the browser.
fn browser_tools() -> Result<PathBuf> {
    let root = |command: &mut Command| -> Option<PathBuf> {
        let out = command.args(["--print", "sysroot"]).output().ok()?;
        let root = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
        let able = root.join("lib/rustlib").join(WASM).join("lib").is_dir();
        able.then(|| root.join("bin"))
    };
    if let Some(bin) = root(&mut Command::new("rustc")) {
        return Ok(bin);
    }
    let list = Command::new("rustup").args(["toolchain", "list"]).output();
    let list = list.map(|o| o.stdout).unwrap_or_default();
    String::from_utf8(list)?
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .find_map(|name| root(Command::new("rustup").args(["run", name, "rustc"])))
        .ok_or(format!("no toolchain has {WASM}; run: rustup target add {WASM}").into())
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!("{command:?}: {status}").into());
    }
    Ok(())
}

/// Replaces a file in one step: a page that loads now never sees half of it, and macOS
/// kills a signed program that is overwritten while it runs.
fn install(from: &Path, to: &Path) -> Result<()> {
    let new = to.with_extension("new");
    std::fs::copy(from, &new)?;
    Ok(std::fs::rename(new, to)?)
}

fn build(page_only: bool) -> Result<()> {
    let rust = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()?;
    let top = rust.join("..").canonicalize()?;
    let tools = browser_tools()?;
    // Builds carry the paths of their source files; leave the home folder's name out.
    let hide = std::env::var("HOME").map(|home| format!("--remap-path-prefix={home}=~"))?;
    let cargo = |arguments: &str| {
        let mut command = Command::new("cargo");
        command.current_dir(&rust).args(arguments.split(' '));
        command
    };
    let browser = |arguments: &str| {
        let mut command = Command::new(tools.join("cargo"));
        command.current_dir(&rust).args(arguments.split(' '));
        command
            .env("RUSTC", tools.join("rustc"))
            .env("RUSTDOC", tools.join("rustdoc"));
        command
    };
    // Two target folders, so the two sides can work at the same time.
    std::thread::scope(|s| {
        let server = s.spawn(|| {
            run(&mut cargo("test --quiet"))?;
            run(&mut cargo("test --quiet --release -p nuri-pack"))
        });
        run(&mut browser(
            "test --quiet -p nuri-ui --target-dir target/ui",
        ))?;
        run(browser(&format!(
            "build --profile web -p nuri-ui --target {WASM} --target-dir target/ui"
        ))
        .env("RUSTFLAGS", &hide))?;
        server.join().map_err(|_| "the server tests panicked")?
    })?;
    let out = rust.join("target/pack");
    let _ = std::fs::remove_dir_all(&out);
    let compiled = rust.join("target/ui").join(WASM).join("web/nuri-ui.wasm");
    pack(&compiled, &out)?;
    for entry in std::fs::read_dir(&out)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            install(&entry.path(), &top.join("web").join(entry.file_name()))?;
        }
    }
    if page_only {
        println!("The page is in web/. A server that runs with --root shows it after a reload.");
        return Ok(());
    }
    // Now that the new page is there: the server takes it in and checks nothing is missing.
    run(cargo("test --quiet --release page_file").env("RUSTFLAGS", &hide))?;
    run(cargo("build --release").env("RUSTFLAGS", &hide))?;
    let program = top.join("bin/ai-usage-dashboard");
    std::fs::create_dir_all(top.join("bin"))?;
    install(&rust.join("target/release/ai-usage-dashboard"), &program)?;
    println!("Built {}", program.display());
    Ok(())
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => build(false),
        ["--ui"] => build(true),
        _ => Err("usage: cargo run --release -p nuri-pack [-- --ui]".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn snippets_move_beside_the_loader() {
        let (text, found) = super::flatten(
            "import { A } from './snippets/x-1/a.js';\nimport { B } from './snippets/x-1/src/b.js';\nlet c;",
        );
        assert_eq!(
            text,
            "import { A } from './nuri-0.js';\nimport { B } from './nuri-1.js';\nlet c;"
        );
        assert_eq!(found, ["x-1/a.js", "x-1/src/b.js"]);
    }
}
