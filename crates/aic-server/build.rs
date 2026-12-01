fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Vendored protoc ⇒ no system protobuf install needed.
    std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    let proto = "../../proto/aits/inference/v1/inference.proto";
    println!("cargo:rerun-if-changed={proto}");
    tonic_build::configure().build_client(false).compile_protos(&[proto], &["../../proto"])?;
    Ok(())
}
