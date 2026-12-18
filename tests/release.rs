//! The release pieces of SPEC-RELEASE R4 that can run without GitHub: the version check of
//! release.yml, the rules of the workflows, the package list and install.sh.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn text(o: &[u8]) -> String {
    String::from_utf8_lossy(o).into_owned()
}

// ---------- install.sh ----------

/// A release as install.sh finds it: an archive with a stand-in `klopf` and SHA256SUMS.
struct FakeRelease {
    dir: tempfile::TempDir,
    home: tempfile::TempDir,
}

const TARGETS: [&str; 4] =
    ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];

impl FakeRelease {
    /// `v9.9.9` with a `klopf` that prints `new`. With `wrong_sum`, SHA256SUMS lies.
    fn new(wrong_sum: bool) -> FakeRelease {
        let dir = tempfile::tempdir().unwrap();
        let release = dir.path().join("v9.9.9");
        std::fs::create_dir(&release).unwrap();
        let mut sums = String::new();
        for target in TARGETS {
            let name = format!("klopf-v9.9.9-{target}");
            let folder = dir.path().join(&name);
            std::fs::create_dir(&folder).unwrap();
            write_exe(&folder.join("klopf"), "#!/bin/sh\necho new \"$@\"\n");
            let archive = release.join(format!("{name}.tar.gz"));
            let ok =
                Command::new("tar").arg("-C").arg(dir.path()).arg("-czf").arg(&archive).arg(&name).status().unwrap();
            assert!(ok.success());
            let sum = if wrong_sum { "0".repeat(64) } else { sha256(&archive) };
            sums.push_str(&format!("{sum}  {name}.tar.gz\n"));
        }
        std::fs::write(release.join("SHA256SUMS"), sums).unwrap();
        FakeRelease { dir, home: tempfile::tempdir().unwrap() }
    }

    fn bin(&self) -> PathBuf {
        self.home.path().join(".local/bin/klopf")
    }

    fn install(&self) -> Output {
        Command::new("sh")
            .arg(root().join("install.sh"))
            .env("HOME", self.home.path())
            .env("KLOPF_VERSION", "v9.9.9")
            .env("KLOPF_DOWNLOAD_URL", format!("file://{}", self.dir.path().display()))
            .env("KLOPF_SERVICE_MANAGER", "files-only")
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .output()
            .unwrap()
    }
}

fn write_exe(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn sha256(path: &Path) -> String {
    let out = Command::new("shasum").args(["-a", "256"]).arg(path).output().unwrap();
    text(&out.stdout).split_whitespace().next().unwrap().to_owned()
}

/// An archive whose checksum does not match is refused, and the old binary stays.
#[test]
fn install_sh_refuses_a_wrong_checksum_and_keeps_the_old_binary() {
    let r = FakeRelease::new(true);
    std::fs::create_dir_all(r.bin().parent().unwrap()).unwrap();
    write_exe(&r.bin(), "#!/bin/sh\necho old\n");
    let out = r.install();
    assert!(!out.status.success(), "{}", text(&out.stdout));
    assert!(text(&out.stderr).contains("checksum"), "{}", text(&out.stderr));
    assert_eq!(std::fs::read_to_string(r.bin()).unwrap(), "#!/bin/sh\necho old\n", "the old binary stays");
    let leftovers: Vec<_> = std::fs::read_dir(r.bin().parent().unwrap()).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "nothing else in the folder");
}

/// The right archive lands in ~/.local/bin, with the next step and a PATH hint.
#[test]
fn install_sh_installs_into_local_bin() {
    let r = FakeRelease::new(false);
    let out = r.install();
    assert!(out.status.success(), "{}{}", text(&out.stdout), text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(stdout.contains("Next: klopf setup"), "{stdout}");
    assert!(stdout.contains("is not on your PATH"), "the PATH hint: {stdout}");
    let run = Command::new(r.bin()).arg("--version").output().unwrap();
    assert_eq!(text(&run.stdout), "new --version\n");
    // Again, with a service installed: an update restarts it.
    let service = if cfg!(target_os = "macos") {
        r.home.path().join("Library/LaunchAgents/klopf.daemon.plist")
    } else {
        r.home.path().join(".config/systemd/user/klopf.service")
    };
    std::fs::create_dir_all(service.parent().unwrap()).unwrap();
    std::fs::write(&service, "stand-in").unwrap();
    let again = r.install();
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert!(text(&again.stdout).contains("new service restart"), "{}", text(&again.stdout));
}

// ---------- the version check of release.yml ----------

fn check(tag: &str, cargo: &str, changelog: &str) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path().join("Cargo.toml");
    let l = dir.path().join("CHANGELOG.md");
    std::fs::write(
        &c,
        format!("[package]\nname = \"klopf\"\nversion = \"{cargo}\"\n\n[dependencies]\nx = {{ version = \"1.0\" }}\n"),
    )
    .unwrap();
    std::fs::write(
        &l,
        format!("# Changelog\n\nText.\n\n## {changelog} - 2026-12-20\n\n- New.\n\n## 0.1.0 - 2026-12-01\n"),
    )
    .unwrap();
    Command::new("sh").arg(root().join("scripts/release-version.sh")).arg(tag).arg(&c).arg(&l).output().unwrap()
}

#[test]
fn the_release_stops_when_the_tag_and_cargo_toml_differ() {
    let out = check("v0.2.1", "0.2.0", "0.2.1");
    assert!(!out.status.success());
    assert_eq!(
        text(&out.stderr),
        "The tag says 0.2.1, Cargo.toml says 0.2.0. Set the version in Cargo.toml and tag again.\n"
    );
    let out = check("v0.2.1", "0.2.1", "0.2.0");
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("the newest section of CHANGELOG.md is 0.2.0"), "{}", text(&out.stderr));
    let out = check("0.2.1", "0.2.1", "0.2.1");
    assert!(!out.status.success(), "a tag without v");
}

#[test]
fn a_release_and_a_pre_release() {
    let out = check("v0.2.0", "0.2.0", "0.2.0");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "version=0.2.0\nprerelease=false\n");
    let out = check("v0.2.0-rc.1", "0.2.0-rc.1", "[0.2.0-rc.1]");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "version=0.2.0-rc.1\nprerelease=true\n");
}

/// The repository's own Cargo.toml and CHANGELOG.md agree.
#[test]
fn cargo_toml_and_the_changelog_agree() {
    let out = Command::new("sh")
        .arg(root().join("scripts/release-version.sh"))
        .arg(format!("v{}", env!("CARGO_PKG_VERSION")))
        .arg(root().join("Cargo.toml"))
        .arg(root().join("CHANGELOG.md"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
}

// ---------- the workflows ----------

fn workflow(name: &str) -> String {
    std::fs::read_to_string(root().join(".github/workflows").join(name)).unwrap()
}

/// The body of one job in a workflow: its lines up to the next job.
fn job(yml: &str, name: &str) -> String {
    let start = yml.find(&format!("\n  {name}:\n")).unwrap_or_else(|| panic!("job {name}")) + 1;
    yml[start..]
        .lines()
        .enumerate()
        .take_while(|(i, l)| *i == 0 || l.is_empty() || l.starts_with("   "))
        .map(|(_, l)| format!("{l}\n"))
        .collect()
}

/// A tag with a suffix gives a pre-release: the crate jobs run only for a release, and only
/// the crate job may publish, behind the environment `release`.
#[test]
fn a_pre_release_tag_publishes_no_crate() {
    let yml = workflow("release.yml");
    let crate_job = job(&yml, "publish-crate");
    assert!(crate_job.contains("if: needs.version.outputs.prerelease == 'false'"), "{crate_job}");
    assert!(crate_job.contains("environment: release"), "{crate_job}");
    assert!(crate_job.contains("cargo publish --locked"));
    let release_job = job(&yml, "publish-release");
    assert!(release_job.contains("if: needs.version.outputs.prerelease == 'false'"), "{release_job}");
    let publishing = yml.lines().filter(|l| !l.trim_start().starts_with('#') && l.contains("cargo publish")).count();
    assert_eq!(publishing, 1, "one publish, in publish-crate");
    let draft = job(&yml, "draft");
    assert!(draft.contains(r#"if [ "$PRERELEASE" = true ]"#) && draft.contains("--prerelease"), "{draft}");
}

/// Every action is pinned to a commit, every workflow starts with a read-only or empty
/// token, and only the jobs that need more ask for it.
#[test]
fn actions_are_pinned_and_permissions_are_small() {
    for name in ["ci.yml", "release.yml"] {
        let yml = workflow(name);
        for line in yml.lines().filter(|l| l.trim_start().starts_with("- uses:") || l.trim_start().starts_with("uses:"))
        {
            let target = line.split("uses:").nth(1).unwrap().trim();
            if target.starts_with("./") {
                continue;
            }
            let sha = target.split('@').nth(1).and_then(|s| s.split_whitespace().next()).unwrap_or("");
            assert!(sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()), "{name}: {line}");
        }
        assert!(
            yml.contains("\npermissions:\n  contents: read\n") || yml.contains("\npermissions: {}\n"),
            "{name}: read-only token at the top"
        );
        assert!(!yml.contains("write-all") && !yml.contains("pull_request_target"), "{name}");
    }
    let release = workflow("release.yml");
    assert_eq!(release.matches("contents: write").count(), 2, "draft and publish-release");
    assert_eq!(release.matches("id-token: write").count(), 2, "attestations and Trusted Publishing");
}

/// The tap follows a release, not a pre-release, after the release is public. Its job has no
/// permission on this repository and is the only one that uses a secret, the deploy key of
/// the environment `homebrew`.
#[test]
fn the_tap_follows_a_release_with_its_own_key_only() {
    let yml = workflow("release.yml");
    let tap = job(&yml, "update-tap");
    assert!(tap.contains("needs: [version, publish-release]"), "{tap}");
    assert!(tap.contains("if: needs.version.outputs.prerelease == 'false'"), "{tap}");
    assert!(tap.contains("environment: homebrew") && tap.contains("permissions: {}"), "{tap}");
    assert!(tap.contains("repository: deemkeen/homebrew-klopf") && tap.contains("sha256sum -c"), "{tap}");
    let secrets: Vec<&str> = yml.lines().filter(|l| l.contains("secrets.")).collect();
    assert_eq!(secrets, ["          ssh-key: ${{ secrets.TAP_DEPLOY_KEY }}"]);
}

// ---------- the package ----------

/// The crate holds src, Cargo.toml, Cargo.lock, the README and the licenses: no spec, no
/// CHECKS.md, nothing from target.
#[test]
fn the_package_holds_no_spec_no_checks_and_nothing_from_target() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["package", "--list", "--allow-dirty", "--locked"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let list = text(&out.stdout);
    for line in list.lines() {
        let allowed = line.starts_with("src/")
            || [
                "Cargo.toml",
                "Cargo.toml.orig",
                "Cargo.lock",
                "README.md",
                "LICENSE-MIT",
                "LICENSE-APACHE",
                ".cargo_vcs_info.json",
            ]
            .contains(&line);
        assert!(allowed, "not for the package: {line}");
    }
    assert!(list.contains("src/main.rs\n") && list.contains("Cargo.lock\n") && list.contains("LICENSE-APACHE\n"));
}
