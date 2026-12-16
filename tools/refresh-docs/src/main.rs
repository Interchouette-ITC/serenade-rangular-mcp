use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    io::Read,
    path::{Component, Path},
    process::Command,
};

use anyhow::{Context, bail, ensure};
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn fetch(url: &str) -> anyhow::Result<Vec<u8>> {
    let output = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--connect-timeout",
            "15",
            "--max-time",
            "120",
            "--user-agent",
            "serenade-rangular-mcp-refresh",
            url,
        ])
        .output()
        .context("run curl")?;
    if !output.status.success() {
        bail!("fetch {url}: {}", String::from_utf8_lossy(&output.stderr));
    }
    Ok(output.stdout)
}

struct Source {
    tag: Option<String>,
    revision: String,
}

fn resolve_commit(repository: &str, reference: &str) -> anyhow::Result<String> {
    let api = format!("https://api.github.com/repos/Interchouette-ITC/{repository}");
    let commit: Value = serde_json::from_slice(&fetch(&format!("{api}/commits/{reference}"))?)?;
    let revision = commit["sha"].as_str().context("missing source commit")?;
    ensure!(
        revision.len() == 40
            && revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "invalid {repository} source commit"
    );
    Ok(revision.to_owned())
}

fn latest_release(repository: &str) -> anyhow::Result<Source> {
    let api = format!("https://api.github.com/repos/Interchouette-ITC/{repository}");
    let release: Value = serde_json::from_slice(&fetch(&format!("{api}/releases/latest"))?)?;
    let tag = release["tag_name"]
        .as_str()
        .context("missing release tag")?;
    ensure!(
        tag.starts_with('v')
            && tag.len() > 1
            && tag[1..].bytes().all(|b| b.is_ascii_digit() || b == b'.'),
        "unsupported {repository} release tag {tag}"
    );
    Ok(Source {
        tag: Some(tag.to_owned()),
        revision: resolve_commit(repository, tag)?,
    })
}

fn safe_path(path: &str) -> bool {
    Path::new(path)
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
}

fn is_example_manifest(path: &str) -> bool {
    (path.starts_with("examples/") || path.starts_with("demo-"))
        && Path::new(path)
            .file_name()
            .is_some_and(|name| name == "Cargo.toml")
}

fn include_source(product: &str, path: &str) -> bool {
    if path.starts_with("docs/api-rust/")
        || path.starts_with("docs/astro/src/content/docs/source-guides/")
        || path == "docs/astro/src/content/docs/components/catalog.md"
    {
        return false;
    }
    let source_path = Path::new(path);
    let name = source_path.file_name().and_then(|value| value.to_str());
    let repository_administration = matches!(
        name,
        Some(
            "CODE_OF_CONDUCT.md"
                | "CONTRIBUTING.md"
                | "RELEASING.md"
                | "SUPPLY-CHAIN.md"
                | "pull_request_template.md"
        )
    ) || (name == Some("SECURITY.md")
        && source_path.parent() == Some(Path::new("docs")))
        || path.starts_with("docs/brand/");
    if repository_administration {
        return false;
    }
    let extension = source_path.extension().and_then(|value| value.to_str());
    let markdown = matches!(extension, Some("md" | "mdx"));
    let crate_readme = path.starts_with("crates/") && path.ends_with("/README.md");
    let documentation = match product {
        "serenade" => {
            path.starts_with("docs-dev/")
                || path.starts_with("docs/astro/src/content/docs/")
                || (path.starts_with("docs/") && !path.starts_with("docs/astro/"))
        }
        "rangular" => path.starts_with("docs/"),
        _ => false,
    };
    let example = match product {
        "serenade" => path.starts_with("examples/"),
        "rangular" => {
            path.starts_with("demo-leptos/")
                || path.starts_with("demo-tauri/")
                || path.starts_with("demo-gpui/")
        }
        _ => false,
    };
    let generated_example = example
        && source_path.components().any(|component| {
            matches!(
                component,
                Component::Normal(name)
                    if matches!(
                        name.to_str(),
                        Some("dist" | "target" | "node_modules" | "gen")
                    )
            )
        });
    (markdown && (documentation || crate_readme))
        || (example
            && !generated_example
            && !is_example_manifest(path)
            && matches!(
                extension,
                Some("md" | "rs" | "html" | "scss" | "css" | "js" | "json" | "toml")
            ))
}

fn validate_source(product: &str, path: &str, text: &str) -> anyhow::Result<()> {
    if product == "serenade" && path == "docs/astro/src/content/docs/how-to/agent-mcp.md" {
        ensure!(
            text.contains("cargo install --locked serenade-rangular-mcp"),
            "upstream agent guide lacks the release install command; refresh after the guide is updated"
        );
        ensure!(
            text.contains("http://127.0.0.1:8765/`"),
            "upstream agent guide lacks the root HTTP endpoint; refresh after the guide is updated"
        );
    }
    Ok(())
}

fn check_published_sources(root: &Path, revision: &str, version: &str) -> anyhow::Result<()> {
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(["metadata", "--locked", "--format-version", "1"])
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .output()
        .context("run cargo metadata")?;
    ensure!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let packages = metadata["packages"]
        .as_array()
        .context("missing packages")?;
    for name in ["rangular-parser", "rangular-expr", "rangular-host"] {
        let package = packages
            .iter()
            .find(|package| {
                package["name"] == name
                    && package["version"] == version
                    && package["source"]
                        .as_str()
                        .is_some_and(|source| source.starts_with("registry+"))
            })
            .with_context(|| format!("missing locked registry package {name} {version}"))?;
        let manifest = package["manifest_path"]
            .as_str()
            .context("missing manifest path")?;
        let vcs_path = Path::new(manifest)
            .parent()
            .context("package directory")?
            .join(".cargo_vcs_info.json");
        let vcs: Value = serde_json::from_slice(
            &fs::read(&vcs_path).with_context(|| format!("read {}", vcs_path.display()))?,
        )?;
        ensure!(
            vcs["git"]["sha1"].as_str() == Some(revision),
            "{name} {version} was published from a different revision than the selected docs"
        );
    }
    Ok(())
}

fn update_parser(root: &Path, version: &str) -> anyhow::Result<()> {
    let cargo: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
    if cargo["dependencies"]["rangular-parser"].as_str() == Some(format!("={version}").as_str()) {
        return Ok(());
    }
    let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(root)
        .args(["add", "--package", "serenade-rangular-mcp"])
        .arg(format!("rangular-parser@={version}"))
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .status()
        .context("update rangular-parser dependency")?;
    ensure!(
        status.success(),
        "failed to update rangular-parser to {version}"
    );
    Ok(())
}

#[derive(Default)]
struct Inventory {
    products: BTreeMap<String, Value>,
    documents: Vec<Value>,
    contents: BTreeMap<String, Vec<u8>>,
}

fn ingest_source_file(
    product: &str,
    path: &str,
    data: Vec<u8>,
    inventory: &mut Inventory,
) -> anyhow::Result<()> {
    let text = std::str::from_utf8(&data).with_context(|| format!("{path} is not UTF-8"))?;
    validate_source(product, path, text)?;
    let title = text
        .lines()
        .find_map(|line| line.strip_prefix("# "))
        .unwrap_or_else(|| {
            Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path)
        })
        .trim();
    let corpus_path = path
        .strip_prefix("docs/astro/src/content/docs/")
        .map_or_else(|| path.to_owned(), |relative| format!("guides/{relative}"));
    let id = format!("{product}/{corpus_path}");
    let hash = Sha256::digest(&data)
        .iter()
        .fold(String::with_capacity(64), |mut output, byte| {
            write!(output, "{byte:02x}").expect("writing to a string cannot fail");
            output
        });
    inventory
        .documents
        .retain(|item| item["id"].as_str() != Some(id.as_str()));
    inventory.documents.push(json!({
        "id": id,
        "product": product,
        "path": path,
        "title": title,
        "sha256": hash
    }));
    inventory.contents.insert(id, data);
    Ok(())
}

fn overlay_local_tree(product: &str, root: &Path, inventory: &mut Inventory) -> anyhow::Result<()> {
    fn walk(
        product: &str,
        root: &Path,
        relative: &Path,
        inventory: &mut Inventory,
    ) -> anyhow::Result<()> {
        for entry in fs::read_dir(root.join(relative))
            .with_context(|| format!("read {}", relative.display()))?
        {
            let entry = entry?;
            let file_name = entry.file_name();
            let file_name = file_name.to_string_lossy();
            if matches!(
                file_name.as_ref(),
                "target" | "node_modules" | "dist" | ".git" | ".cursor"
            ) {
                continue;
            }
            let path = relative.join(file_name.as_ref());
            if entry.file_type()?.is_dir() {
                walk(product, root, &path, inventory)?;
                continue;
            }
            let path = path
                .to_str()
                .with_context(|| format!("non-UTF-8 path under {}", root.display()))?;
            if !include_source(product, path) {
                continue;
            }
            let data = fs::read(root.join(path)).with_context(|| format!("read {path}"))?;
            ingest_source_file(product, path, data, inventory)?;
        }
        Ok(())
    }
    for prefix in ["docs", "crates", "demo-gpui", "demo-leptos", "demo-tauri"] {
        if root.join(prefix).is_dir() {
            walk(product, root, Path::new(prefix), inventory)?;
        }
    }
    Ok(())
}

fn refresh_product(
    product: &str,
    repository: &str,
    source: &Source,
    inventory: &mut Inventory,
) -> anyhow::Result<()> {
    let url = format!(
        "https://api.github.com/repos/Interchouette-ITC/{repository}/tarball/{}",
        source.revision
    );
    let archive = fetch(&url)?;
    let mut archive = tar::Archive::new(GzDecoder::new(archive.as_slice()));
    let before = inventory.documents.len();
    let mut source_version = None;
    for item in archive.entries().context("read release archive")? {
        let mut item = item.context("read archive entry")?;
        if !item.header().entry_type().is_file() {
            continue;
        }
        let archive_path = item.path()?.into_owned();
        let mut components = archive_path.components();
        components.next().context("missing archive root")?;
        let path = components.as_path();
        let path = path.to_str().context("non-UTF-8 archive path")?;
        ensure!(safe_path(path), "unsafe source path: {path}");
        if path == "Cargo.toml" {
            let mut manifest = String::new();
            item.read_to_string(&mut manifest)?;
            let cargo: toml::Value = toml::from_str(&manifest)?;
            source_version = Some(
                cargo["workspace"]["package"]["version"]
                    .as_str()
                    .context("missing workspace version")?
                    .to_owned(),
            );
            continue;
        }
        if !include_source(product, path) {
            continue;
        }
        let mut data = Vec::new();
        item.read_to_end(&mut data)?;
        ingest_source_file(product, path, data, inventory)?;
    }
    ensure!(
        inventory.documents.len() > before,
        "{product}: no documents found"
    );
    let version = source_version.context("missing release workspace manifest")?;
    if let Some(tag) = &source.tag {
        ensure!(
            *tag == format!("v{version}"),
            "{product}: release tag {tag} does not match workspace version {version}"
        );
    }
    inventory.products.insert(
        product.to_owned(),
        json!({
            "version": version,
            "revision": source.revision,
            "status": if source.tag.is_some() { "tagged source" } else { "development snapshot" },
            "tag": source.tag,
            "repository": format!("https://github.com/Interchouette-ITC/{repository}")
        }),
    );
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .context("refresh-docs must be under tools/")?;
    let serenade = Source {
        tag: None,
        revision: resolve_commit("Serenade", "dev")?,
    };
    let rangular = Source {
        tag: None,
        revision: resolve_commit("rangular", "dev")?,
    };
    let parser_release = latest_release("rangular")?;
    let version = parser_release
        .tag
        .as_deref()
        .context("missing Rangular release tag")?
        .strip_prefix('v')
        .context("invalid Rangular tag")?;
    let mut inventory = Inventory::default();
    refresh_product("serenade", "Serenade", &serenade, &mut inventory)?;
    refresh_product("rangular", "rangular", &rangular, &mut inventory)?;
    if let Ok(local) = std::env::var("RANGULAR_LOCAL_ROOT") {
        let local_root = Path::new(&local);
        ensure!(
            local_root.is_dir(),
            "RANGULAR_LOCAL_ROOT is not a directory"
        );
        overlay_local_tree("rangular", local_root, &mut inventory)?;
    }
    for required in [
        "rangular/docs/GPUI.md",
        "rangular/docs/GPUI-SCSS.md",
        "rangular/demo-gpui/README.md",
    ] {
        ensure!(
            inventory.contents.contains_key(required),
            "missing required corpus document {required} after refresh"
        );
    }
    update_parser(root, version)?;
    check_published_sources(root, &parser_release.revision, version)?;
    let Inventory {
        products,
        mut documents,
        contents,
    } = inventory;
    documents.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    let output = root.join("corpus/documents");
    let manifest_path = root.join("corpus/manifest.json");
    if manifest_path.exists() {
        let previous: Value = serde_json::from_slice(&fs::read(&manifest_path)?)?;
        for item in previous["documents"]
            .as_array()
            .context("missing previous documents")?
        {
            let id = item["id"]
                .as_str()
                .context("missing previous document ID")?;
            ensure!(safe_path(id), "unsafe old document path: {id}");
            if !contents.contains_key(id) {
                let path = output.join(id);
                match fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(error).with_context(|| format!("remove obsolete {id}"));
                    }
                }
            }
        }
    }
    for (id, data) in &contents {
        let path = output.join(id);
        fs::create_dir_all(path.parent().context("document parent")?)?;
        fs::write(&path, data).with_context(|| format!("write {}", path.display()))?;
    }
    let manifest = json!({"products": products, "documents": documents});
    let mut serialized = serde_json::to_string_pretty(&manifest)?;
    serialized.push('\n');
    fs::write(manifest_path, serialized)?;
    println!(
        "Refreshed {} documents from Serenade dev and Rangular dev; parser uses Rangular {}.",
        contents.len(),
        parser_release
            .tag
            .as_deref()
            .context("missing Rangular release tag")?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Inventory, include_source, ingest_source_file, is_example_manifest, overlay_local_tree,
        update_parser, validate_source,
    };
    use std::{fs, path::Path};

    #[test]
    fn excludes_example_manifests_from_refresh() {
        assert!(is_example_manifest(
            "examples/demo-universal/apps/demo-front/Cargo.toml"
        ));
        assert!(is_example_manifest("demo-leptos/Cargo.toml"));
        assert!(!is_example_manifest("examples/demo-app/src/main.rs"));
    }

    #[test]
    fn refresh_rejects_outdated_agent_guidance() {
        let path = "docs/astro/src/content/docs/how-to/agent-mcp.md";
        assert!(
            validate_source("serenade", path, "cargo install --locked --path /checkout").is_err()
        );
        assert!(
            validate_source(
                "serenade",
                path,
                "cargo install --locked serenade-rangular-mcp"
            )
            .is_err()
        );
        assert!(
            validate_source(
                "serenade",
                path,
                "cargo install --locked serenade-rangular-mcp http://127.0.0.1:8765/`"
            )
            .is_ok()
        );
    }

    #[test]
    fn includes_documentation_trees_and_crate_guides() {
        for (product, path) in [
            ("serenade", "docs/astro/src/content/docs/index.mdx"),
            (
                "serenade",
                "docs/astro/src/content/docs/how-to/agent-mcp.md",
            ),
            ("serenade", "docs-dev/SECURITY.md"),
            ("serenade", "docs-dev/FORMS.md"),
            ("serenade", "crates/serenade-form/README.md"),
            ("rangular", "docs/SPEC.md"),
            ("rangular", "docs/GPUI.md"),
            ("rangular", "demo-gpui/src/app/root.rs"),
            ("rangular", "crates/rangular-build/README.md"),
        ] {
            assert!(include_source(product, path), "{product}: {path}");
        }
        assert!(!include_source("serenade", "docs/astro/package.json"));
        assert!(!include_source("rangular", "demo-leptos/Cargo.toml"));
        assert!(!include_source("rangular", "demo-gpui/Cargo.toml"));
        assert!(include_source("rangular", "docs/GPUI-SCSS.md"));
    }

    #[test]
    fn excludes_repository_administration() {
        for product in ["serenade", "rangular"] {
            for directory in ["docs", "docs/nested", "docs-dev", "examples"] {
                for name in [
                    "CODE_OF_CONDUCT.md",
                    "CONTRIBUTING.md",
                    "RELEASING.md",
                    "SUPPLY-CHAIN.md",
                    "pull_request_template.md",
                ] {
                    let path = format!("{directory}/{name}");
                    assert!(!include_source(product, &path), "{product}: {path}");
                }
            }
            assert!(!include_source(product, "docs/SECURITY.md"));
            assert!(!include_source(product, "docs/brand/README.md"));
        }
    }

    #[test]
    fn excludes_generated_documentation() {
        for product in ["serenade", "rangular"] {
            assert!(!include_source(
                product,
                "docs/api-rust/static.files/LICENSE.md"
            ));
        }
        assert!(!include_source(
            "serenade",
            "docs/astro/src/content/docs/source-guides/example.md"
        ));
        assert!(!include_source(
            "serenade",
            "docs/astro/src/content/docs/components/catalog.md"
        ));
        for path in [
            "examples/demo-monorepo/apps/demo-spa/dist/index.html",
            "examples/demo-html/target/generated.rs",
            "demo-leptos/node_modules/dependency/index.js",
            "demo-tauri/src/gen/schemas/desktop-schema.json",
        ] {
            let product = if path.starts_with("examples/") {
                "serenade"
            } else {
                "rangular"
            };
            assert!(!include_source(product, path), "{product}: {path}");
        }
    }

    #[test]
    fn updates_outdated_parser_and_lockfile() -> anyhow::Result<()> {
        let project = tempfile::tempdir()?;
        fs::create_dir(project.path().join("src"))?;
        fs::create_dir(project.path().join(".cargo"))?;
        fs::write(project.path().join("src/main.rs"), "fn main() {}\n")?;
        fs::write(
            project.path().join(".cargo/config.toml"),
            "[net]\noffline = true\n",
        )?;
        fs::write(
            project.path().join("Cargo.toml"),
            "[package]\nname = \"serenade-rangular-mcp\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             [dependencies]\nrangular-parser = \"=0.0.0\"\n",
        )?;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap();
        let manifest: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
        let version = manifest["dependencies"]["rangular-parser"]
            .as_str()
            .unwrap()
            .strip_prefix('=')
            .unwrap();
        update_parser(project.path(), version)?;
        let updated: toml::Value =
            toml::from_str(&fs::read_to_string(project.path().join("Cargo.toml"))?)?;
        assert_eq!(
            updated["dependencies"]["rangular-parser"].as_str(),
            Some(format!("={version}").as_str())
        );
        assert!(project.path().join("Cargo.lock").exists());
        Ok(())
    }

    #[test]
    fn ingest_source_file_records_title_hash_and_astro_guide_id() -> anyhow::Result<()> {
        let mut inventory = Inventory::default();
        let headed = b"# Spec\nbody\n".to_vec();
        ingest_source_file("rangular", "docs/SPEC.md", headed.clone(), &mut inventory)?;
        assert_eq!(inventory.documents.len(), 1);
        assert_eq!(inventory.documents[0]["id"], "rangular/docs/SPEC.md");
        assert_eq!(inventory.documents[0]["title"], "Spec");
        assert_eq!(
            inventory.contents.get("rangular/docs/SPEC.md"),
            Some(&headed)
        );

        let untitled = b"fn main() {}\n".to_vec();
        ingest_source_file(
            "rangular",
            "demo-gpui/src/main.rs",
            untitled,
            &mut inventory,
        )?;
        assert_eq!(
            inventory.documents[1]["id"],
            "rangular/demo-gpui/src/main.rs"
        );
        assert_eq!(inventory.documents[1]["title"], "main.rs");

        let guide =
            b"# Agent\ncargo install --locked serenade-rangular-mcp http://127.0.0.1:8765/`\n"
                .to_vec();
        ingest_source_file(
            "serenade",
            "docs/astro/src/content/docs/how-to/agent-mcp.md",
            guide,
            &mut inventory,
        )?;
        assert_eq!(
            inventory.documents[2]["id"],
            "serenade/guides/how-to/agent-mcp.md"
        );
        assert_eq!(inventory.documents[2]["title"], "Agent");

        ingest_source_file(
            "rangular",
            "docs/SPEC.md",
            b"# Spec v2\n".to_vec(),
            &mut inventory,
        )?;
        let specs: Vec<_> = inventory
            .documents
            .iter()
            .filter(|item| item["id"] == "rangular/docs/SPEC.md")
            .collect();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0]["title"], "Spec v2");
        Ok(())
    }

    #[test]
    fn ingest_source_file_rejects_invalid_utf8_and_stale_agent_guide() {
        let mut inventory = Inventory::default();
        assert!(
            ingest_source_file("rangular", "docs/SPEC.md", vec![0xff], &mut inventory).is_err()
        );
        assert!(
            ingest_source_file(
                "serenade",
                "docs/astro/src/content/docs/how-to/agent-mcp.md",
                b"# Bad\ncargo install --locked --path /checkout\n".to_vec(),
                &mut inventory,
            )
            .is_err()
        );
    }

    #[test]
    fn overlay_local_tree_ingests_docs_and_skips_noise() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        fs::create_dir_all(root.path().join("docs"))?;
        fs::create_dir_all(root.path().join("demo-gpui/src"))?;
        fs::create_dir_all(root.path().join("demo-gpui/target"))?;
        fs::create_dir_all(root.path().join("crates/rangular/src"))?;
        fs::write(root.path().join("docs/GPUI.md"), "# GPUI\n")?;
        fs::write(root.path().join("docs/CODE_OF_CONDUCT.md"), "# Skip\n")?;
        fs::write(root.path().join("demo-gpui/README.md"), "# Demo\n")?;
        fs::write(root.path().join("demo-gpui/src/lib.rs"), "pub fn x() {}\n")?;
        fs::write(root.path().join("demo-gpui/Cargo.toml"), "[package]\n")?;
        fs::write(root.path().join("demo-gpui/target/out.rs"), "ignored\n")?;
        fs::write(root.path().join("crates/rangular/README.md"), "# Crate\n")?;

        let mut inventory = Inventory::default();
        overlay_local_tree("rangular", root.path(), &mut inventory)?;
        let ids: Vec<_> = inventory
            .documents
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect();
        assert!(ids.contains(&"rangular/docs/GPUI.md".to_owned()));
        assert!(ids.contains(&"rangular/demo-gpui/README.md".to_owned()));
        assert!(ids.contains(&"rangular/demo-gpui/src/lib.rs".to_owned()));
        assert!(ids.contains(&"rangular/crates/rangular/README.md".to_owned()));
        assert!(!ids.iter().any(|id| id.contains("CODE_OF_CONDUCT")));
        assert!(!ids.iter().any(|id| id.contains("Cargo.toml")));
        assert!(!ids.iter().any(|id| id.contains("target/")));
        Ok(())
    }
}
