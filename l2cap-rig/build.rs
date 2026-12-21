//! CoreBluetooth is privacy-gated: a process that touches it without an
//! `NSBluetoothAlwaysUsageDescription` in its Info.plist is killed on the spot,
//! and a bare executable has no bundle to carry one. Embed the plist in the
//! pump's `__TEXT,__info_plist` section, where the OS looks for an unbundled
//! tool's — the same way `Amperstrand/fips` does for its daemon.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let plist =
            std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("packaging/macos/Info.plist");
        println!("cargo:rerun-if-changed={}", plist.display());
        println!(
            "cargo:rustc-link-arg-bin=l2cap-pump=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            plist.display()
        );
    }
}
