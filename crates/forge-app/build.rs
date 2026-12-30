//! Embeds the Bracer icon in the Windows executable (file icon, taskbar, window).

fn main() {
    println!("cargo:rerun-if-changed=bracer.rc");
    println!("cargo:rerun-if-changed=../../assets/bracer.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        embed_resource::compile("bracer.rc", embed_resource::NONE).manifest_required().unwrap();
    }
}
