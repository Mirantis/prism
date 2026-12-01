//! The bindings that `wit-bindgen` generates from the `extension` world.

wit_bindgen::generate!({
    path: "../wit",
    world: "extension",
    pub_export_macro: true,
    export_macro_name: "__export_extension_world",
    default_bindings_module: "prism_extension::bindings",
});
