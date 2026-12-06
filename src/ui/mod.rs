//! GTK interface: editor window and screen ↔ image mapping.

pub mod editor;
pub mod view;

use gtk::gio;

/// Registers the resources embedded in the binary. The application adds
/// their `icons` folder to the icon theme by itself.
pub fn register_resources() {
    gio::resources_register_include!("scrnsht.gresource").expect("embedded resources unreadable");
}

#[cfg(test)]
mod tests {
    use gtk::gio;

    #[test]
    fn pointer_icon_is_embedded() {
        super::register_resources();
        let path = "/io/scrnsht/Scrnsht/icons/scalable/actions/scrnsht-pointer-symbolic.svg";
        let svg = gio::resources_lookup_data(path, gio::ResourceLookupFlags::NONE)
            .expect("icon missing from the resources");
        assert!(svg.starts_with(b"<svg"));
    }
}
