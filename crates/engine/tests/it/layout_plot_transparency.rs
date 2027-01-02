//! #2414: plot transparency goes with its layout through a copy, a rename and a save.

use cadcraft_engine::Session;
use serde_json::json;

#[test]
fn a_copied_and_renamed_layout_keeps_plot_transparency_through_a_save() {
    let mut s = Session::new();
    s.execute("pagesetup", &json!({"layout": "Layout1", "plotTransparency": true})).unwrap();
    s.execute("layout.copy", &json!({"from": "Layout1", "to": "Copy"})).unwrap();
    s.execute("layout.rename", &json!({"from": "Layout1", "to": "Renamed"})).unwrap();
    let bytes = cadcraft_io::write(s.doc().unwrap(), "a.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "a.dxf").unwrap();
    for name in ["Copy", "Renamed"] {
        assert!(back.layouts.iter().find(|l| l.name == name).unwrap().page.plot_transparency, "{name}");
    }
}
