fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Contract vendored from the ai-core repo (source of truth). Vendored protoc ⇒ no system install.
    std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    let proto = "proto/aits/inference/v1/inference.proto";
    println!("cargo:rerun-if-changed={proto}");
    tonic_build::configure().build_server(false).compile_protos(&[proto], &["proto"])?;
    Ok(())
}
