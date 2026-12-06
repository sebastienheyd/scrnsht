// Compiles the resources (icons) embedded in the binary.
fn main() {
    glib_build_tools::compile_resources(
        &["data"],
        "data/resources.gresource.xml",
        "scrnsht.gresource",
    );
}
