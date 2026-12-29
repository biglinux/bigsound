#![expect(
    clippy::disallowed_methods,
    reason = "tests read only files they made, the repository holds or /proc shows"
)]

use std::fs::{self, read_to_string};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The repository's root, which holds the package recipe.
fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn file_names(folder: &Path) -> Vec<String> {
    let names: Vec<String> = fs::read_dir(folder)
        .expect("the folder is readable")
        .map(|entry| {
            let name = entry.expect("the folder is readable").file_name();
            name.into_string().expect("the project's names are UTF-8")
        })
        .collect();
    assert!(!names.is_empty(), "{} is empty", folder.display());
    names
}

/// Exercise the real package() function without compiling, installing a
/// package, running its hooks or accessing the user's audio services.
/// Placeholder binaries are input data, never executed. Runtime resources
/// remain read-only in the checkout and all output stays in a private tree.
fn stage_package_recipe(root: &Path, temporary: &Path) -> PathBuf {
    let srcdir = temporary.join("source tree");
    let release = srcdir.join("target/release");
    let package = temporary.join("staged package");
    fs::create_dir_all(&release).expect("the scratch tree is writable");
    fs::create_dir_all(&package).expect("the scratch tree is writable");
    for binary in [
        "libbig_bass.so",
        "libbig_clarity.so",
        "libbig_space.so",
        "libbig_cross.so",
        "libbig_eq.so",
        "libbig_loud.so",
        "bigsound",
        "bigsound-app",
        "biglinux-microphone-cli",
    ] {
        fs::write(release.join(binary), b"fixture\n").expect("the scratch tree is writable");
    }
    // package() reads the checkout and writes only below pkgdir.
    symlink(root, srcdir.join("bigsound")).expect("the scratch tree takes a link");

    let output = Command::new("/usr/bin/timeout")
        .args([
            "--kill-after=1s",
            "20s",
            "/usr/bin/bash",
            "--noprofile",
            "--norc",
            "-euc",
            "source \"$1\"; srcdir=$2; pkgdir=$3; package",
            "package-fixture",
        ])
        .arg(root.join("pkgbuild/PKGBUILD"))
        .arg(srcdir)
        .arg(&package)
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .output()
        .expect("execute package recipe in the disposable source tree");
    assert!(
        output.status.success(),
        "package() failed: {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    package
}

#[test]
fn main_pkgbuild_installs_wireplumber_files() {
    let root = repository();
    let temporary = tempfile::tempdir().unwrap();
    let package = stage_package_recipe(&root, temporary.path());

    // Verify the effects of package(), not whether its source lists each
    // resource individually. A bulk install is equally valid, but omitting
    // either policy file must still fail this regression.
    for (source, path) in [
        (
            "crates/biglinux-microphone/data/wireplumber/scripts/biglinux/echo-cancel-routing.lua",
            "usr/share/wireplumber/scripts/biglinux/echo-cancel-routing.lua",
        ),
        (
            "crates/biglinux-microphone/data/wireplumber/wireplumber.conf.d/60-biglinux-echo-cancel-routing.conf",
            "usr/share/wireplumber/wireplumber.conf.d/60-biglinux-echo-cancel-routing.conf",
        ),
        (
            "configs/alsa/70-bigsound-surround.conf",
            "usr/share/alsa/alsa.conf.d/70-bigsound-surround.conf",
        ),
    ] {
        let original = root.join(source);
        let installed = package.join(path);
        assert!(original.is_file(), "{source} must exist in the source tree");
        assert!(installed.is_file(), "package() did not install {path}");
        assert_eq!(
            fs::read(&installed).unwrap(),
            fs::read(original).unwrap(),
            "package() changed the contents of {path}"
        );
        let mode = fs::metadata(installed).unwrap().permissions().mode();
        assert_eq!(mode & 0o444, 0o444, "{path} must be readable");
        assert_eq!(mode & 0o6022, 0, "unsafe installed permissions for {path}");
    }
    assert_eq!(
        fs::read_link(package.join("etc/alsa/conf.d/70-bigsound-surround.conf")).unwrap(),
        Path::new("/usr/share/alsa/alsa.conf.d/70-bigsound-surround.conf"),
        "ALSA reads what /etc/alsa/conf.d links"
    );
    // Every script, configuration and unit of the checkout ships.
    for (source, installed) in [
        (
            "configs/wireplumber/scripts/bigsound",
            "usr/share/wireplumber/scripts/bigsound",
        ),
        (
            "crates/biglinux-microphone/data/wireplumber/scripts/biglinux",
            "usr/share/wireplumber/scripts/biglinux",
        ),
        (
            "crates/biglinux-microphone/data/wireplumber/wireplumber.conf.d",
            "usr/share/wireplumber/wireplumber.conf.d",
        ),
        (
            "crates/biglinux-microphone/data/systemd",
            "usr/lib/systemd/user",
        ),
    ] {
        for name in file_names(&root.join(source)) {
            assert!(
                package.join(installed).join(&name).is_file(),
                "{source}/{name} is left out"
            );
        }
    }
    let pipewire: Vec<String> = ["pipewire.conf.d", "pipewire-pulse.conf.d"]
        .iter()
        .flat_map(|folder| file_names(&package.join("usr/share/pipewire").join(folder)))
        .collect();
    for name in file_names(&root.join("configs/pipewire")) {
        assert!(
            pipewire.contains(&name),
            "configs/pipewire/{name} is left out"
        );
    }
    for unit in [
        "bigsound-sync.service",
        "bigsound-faults.path",
        "bigsound-faults.service",
    ] {
        assert!(
            package.join("usr/lib/systemd/user").join(unit).is_file(),
            "{unit} is left out"
        );
    }
    assert_eq!(
        read_to_string(package.join("usr/lib/systemd/user-preset/80-bigsound.preset")).unwrap(),
        "enable bigsound-sync.service\nenable bigsound-faults.path\nenable biglinux-microphone.service\n"
    );
    // A GNU message catalog starts with its magic number, in either byte order.
    let catalog =
        fs::read(package.join("usr/share/locale/pt_BR/LC_MESSAGES/biglinux-microphone.mo"))
            .unwrap();
    assert!(
        catalog.starts_with(&[0xde, 0x12, 0x04, 0x95])
            || catalog.starts_with(&[0x95, 0x04, 0x12, 0xde])
    );
    // Every catalog ships.
    let shipped = fs::read_dir(package.join("usr/share/locale"))
        .unwrap()
        .filter(|locale| {
            let catalog = locale.as_ref().unwrap().path();
            catalog.join("LC_MESSAGES/biglinux-microphone.mo").is_file()
        })
        .count();
    let catalogs = fs::read_dir(repository().join("microphone/po"))
        .unwrap()
        .filter(|file| {
            file.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|kind| kind == "po")
        })
        .count();
    assert_eq!(shipped, catalogs);
    assert_eq!(
        fs::read(package.join("usr/bin/biglinux-microphone-cli")).unwrap(),
        b"fixture\n",
        "package() did not install the command as built"
    );
    let docs = package.join("usr/share/doc/bigsound");
    for document in [
        "README.md",
        "docs/user/en/troubleshooting.md",
        "docs/user/pt-BR/troubleshooting.md",
        "docs/microphone-cli.md",
    ] {
        assert!(docs.join(document).is_file(), "{document} is not installed");
    }
    // The old window's command stays, opening Speak, for launchers that still
    // run it.
    let launcher = package.join("usr/bin/biglinux-microphone");
    assert_eq!(
        fs::metadata(launcher).unwrap().permissions().mode() & 0o777,
        0o755
    );
    // The other paths of the Python microphone window earlier packages owned:
    // an upgrade removes them only while package() installs none.
    for retired in [
        "usr/lib/biglinux-microphone",
        "usr/share/biglinux-microphone",
        "usr/share/applications/br.com.biglinux.microphone.desktop",
        "usr/share/metainfo/br.com.biglinux.microphone.metainfo.xml",
        "usr/share/icons/hicolor/scalable/apps/br.com.biglinux.microphone.svg",
        "usr/share/licenses/bigsound/LICENSE.big-gtk-kit",
        "usr/share/licenses/bigsound/LICENSE.subprocess",
    ] {
        assert!(
            package.join(retired).symlink_metadata().is_err(),
            "package() installs {retired}"
        );
    }
    // Nothing of the package hooks into pacman transactions.
    assert!(!package.join("usr/share/libalpm").exists());
}

#[test]
fn package_hooks_leave_homes_alone() {
    let root = repository();
    let install_hook = read_to_string(root.join("pkgbuild/bigsound.install")).unwrap();
    let pkgbuild = read_to_string(root.join("pkgbuild/PKGBUILD")).unwrap();

    for forbidden in [
        "/home/*",
        "/run/user",
        "bluez.lua",
        "pipewire-filter-bluetooth",
    ] {
        assert!(
            !install_hook.contains(forbidden) && !pkgbuild.contains(forbidden),
            "packaging must not contain foreign mutation target {forbidden}"
        );
    }
}

#[test]
fn bigsound_package_replaces_the_microphone_packages() {
    let pkgbuild = read_to_string(repository().join("pkgbuild/PKGBUILD")).unwrap();
    assert!(pkgbuild.contains("pkgname=bigsound"));
    for declaration in [
        "provides=('biglinux-noise-reduction-pipewire' 'biglinux-microphone')",
        "conflicts=('biglinux-noise-reduction-pipewire' 'biglinux-microphone')",
        "replaces=('biglinux-noise-reduction-pipewire' 'biglinux-microphone')",
    ] {
        assert!(pkgbuild.contains(declaration), "missing {declaration}");
    }
}

#[test]
fn command_keeps_system_allocator() {
    // No Rust target pulls a custom allocator, and packaging never forces one through
    // the environment, which every child the tools launch would inherit.
    let cargo = read_to_string("Cargo.toml").unwrap();
    let pkgbuild = read_to_string(repository().join("pkgbuild/PKGBUILD")).unwrap();

    assert!(
        !cargo.contains("jemalloc"),
        "Cargo.toml must not pull a custom allocator"
    );
    for forbidden in ["LD_PRELOAD=", "MALLOC_CONF="] {
        assert!(
            !pkgbuild.contains(forbidden),
            "allocator activation must not be inherited through {forbidden}"
        );
    }
    assert!(
        !read_to_string("src/bin/cli.rs")
            .unwrap()
            .contains("jemalloc"),
        "the command must keep the system allocator"
    );
}
