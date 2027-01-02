//! #2414: a layout's "Plot transparency" option was lost on open and on save.
//!
//! It is not a plot layout flag: AutoCAD keeps it as extended data on the LAYOUT object, under the
//! registered application `PLOTTRANSPARENCY`, as a 1071 group of 1. Source: the comment in
//! ezdxf's `src/ezdxf/entities/layout.py`.

use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Solid, Space, Transparency};
use cadcraft_geom::Vec3;
use cadcraft_io::{read, write};

const APP: &str = "PLOTTRANSPARENCY";

type Group = (i32, String);

fn drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    d.layouts = vec![Layout::new("SHEET", 1)].into();
    d
}

/// A saved DXF as (group code, value) pairs.
fn groups(dxf: &[u8]) -> Vec<Group> {
    let text = String::from_utf8(dxf.to_vec()).unwrap();
    let mut lines = text.lines();
    let mut out = Vec::new();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        out.push((code.trim().parse().unwrap(), value.trim().to_string()));
    }
    out
}

fn text(groups: &[Group]) -> Vec<u8> {
    groups.iter().map(|(c, v)| format!("{c}\r\n{v}\r\n")).collect::<String>().into_bytes()
}

/// Where the LAYOUT object named `name` starts and ends.
fn layout_record(g: &[Group], name: &str) -> (usize, usize) {
    let starts = g.iter().enumerate().filter(|(_, (c, v))| *c == 0 && v == "LAYOUT").map(|(i, _)| i);
    for start in starts {
        let end = start + 1 + g[start + 1..].iter().position(|(c, _)| *c == 0).unwrap();
        let record = &g[start..end];
        let marker = record.iter().position(|(c, v)| *c == 100 && v == "AcDbLayout").unwrap();
        if record[marker..].iter().any(|(c, v)| *c == 1 && v == name) {
            return (start, end);
        }
    }
    panic!("no LAYOUT {name}");
}

/// The DXF of [`drawing`] with `extra` appended to the LAYOUT named `name`, as another program's
/// file has it.
fn with_layout_groups(name: &str, extra: &[(i32, &str)]) -> Vec<u8> {
    added_to(&drawing(), name, extra)
}

/// The DXF of `d` with `extra` appended to its LAYOUT named `name`.
fn added_to(d: &Drawing, name: &str, extra: &[(i32, &str)]) -> Vec<u8> {
    let mut g = groups(&write(d, "a.dxf").unwrap());
    let (_, end) = layout_record(&g, name);
    g.splice(end..end, extra.iter().map(|(c, v)| (*c, v.to_string())));
    text(&g)
}

/// The groups of the `PLOTTRANSPARENCY` record on the LAYOUT named `name`, after its 1001.
fn record(dxf: &[u8], name: &str) -> Option<Vec<Group>> {
    let g = groups(dxf);
    let (start, end) = layout_record(&g, name);
    let record = &g[start..end];
    let starts: Vec<usize> = record.iter().enumerate().filter(|(_, (c, v))| *c == 1001 && v == APP).map(|(i, _)| i).collect();
    assert!(starts.len() <= 1, "one record per application");
    let at = *starts.first()?;
    Some(record[at + 1..].iter().take_while(|(c, _)| *c != 1001).cloned().collect())
}

fn pairs(g: &[(i32, &str)]) -> Vec<Group> {
    g.iter().map(|(c, v)| (*c, v.to_string())).collect()
}

fn registered(dxf: &[u8]) -> usize {
    let g = groups(dxf);
    g.windows(3).filter(|w| w[0].0 == 100 && w[0].1 == "AcDbRegAppTableRecord" && w[1].0 == 2 && w[1].1 == APP).count()
}

fn sheet(d: &Drawing) -> bool {
    d.layouts.iter().find(|l| l.name == "SHEET").unwrap().page.plot_transparency
}

fn model(d: &Drawing) -> bool {
    d.model_page.as_ref().unwrap().plot_transparency
}

const ON: [(i32, &str); 2] = [(1001, APP), (1071, "1")];

#[test]
fn a_layouts_extended_data_turns_plot_transparency_on() {
    let d = read(&with_layout_groups("SHEET", &ON), "a.dxf").unwrap();
    assert!(sheet(&d));
    assert!(!model(&d), "another layout's data is not this one's");
    let d = read(&with_layout_groups("Model", &ON), "a.dxf").unwrap();
    assert!(model(&d));
    assert!(!sheet(&d));
}

#[test]
fn plot_flags_and_a_zero_leave_plot_transparency_off() {
    let mut g = groups(&write(&drawing(), "a.dxf").unwrap());
    let (start, end) = layout_record(&g, "SHEET");
    let flags = g[start..end].iter().position(|(c, _)| *c == 70).unwrap() + start;
    let value: i64 = g[flags].1.parse().unwrap();
    // UpdatePaper (DXF Reference, PLOTSETTINGS group 70).
    g[flags].1 = (value | 2048).to_string();
    assert!(!sheet(&read(&text(&g), "a.dxf").unwrap()));
    let zero = with_layout_groups("SHEET", &[(1001, APP), (1071, "0")]);
    let d = read(&zero, "a.dxf").unwrap();
    assert!(!sheet(&d));
    // The file's own record is saved as it was.
    assert_eq!(record(&write(&d, "a.dxf").unwrap(), "SHEET"), Some(pairs(&[(1071, "0")])));
}

#[test]
fn a_damaged_record_is_left_out() {
    for bad in [(1071, "yes"), (1002, "{"), (1002, "}"), (40, "1.0")] {
        let d = read(&with_layout_groups("SHEET", &[(1001, APP), (1071, "1"), bad]), "a.dxf").unwrap();
        assert!(!sheet(&d), "{bad:?}");
        assert_eq!(record(&write(&d, "a.dxf").unwrap(), "SHEET"), None, "{bad:?}");
    }
}

#[test]
fn plot_transparency_is_saved_on_the_layout_that_has_it() {
    let mut d = drawing();
    let off = write(&d, "a.dxf").unwrap();
    assert_eq!(registered(&off), 0);
    assert_eq!(record(&off, "SHEET"), None);
    d.layouts.last_mut().unwrap().page.plot_transparency = true;
    let on = write(&d, "a.dxf").unwrap();
    assert_eq!(record(&on, "SHEET"), Some(pairs(&[(1071, "1")])));
    assert_eq!(record(&on, "Model"), None);
    assert_eq!(registered(&on), 1);
    // The plot flags say nothing about it.
    let flags = |dxf: &[u8]| {
        let g = groups(dxf);
        let (start, end) = layout_record(&g, "SHEET");
        g[start..end].iter().find(|(c, _)| *c == 70).cloned()
    };
    assert_eq!(flags(&on), flags(&off));
    assert!(sheet(&read(&on, "a.dxf").unwrap()));
}

#[test]
fn model_space_keeps_plot_transparency_through_a_save() {
    let d = read(&with_layout_groups("Model", &ON), "a.dxf").unwrap();
    let saved = write(&d, "a.dxf").unwrap();
    assert_eq!(record(&saved, "Model"), Some(pairs(&[(1071, "1")])));
    assert_eq!(record(&saved, "SHEET"), None);
}

#[test]
fn turning_plot_transparency_off_and_on_again_is_saved() {
    let mut d = read(&with_layout_groups("SHEET", &ON), "a.dxf").unwrap();
    d.layouts.last_mut().unwrap().page.plot_transparency = false;
    let off = write(&d, "a.dxf").unwrap();
    assert_eq!(record(&off, "SHEET"), None);
    let mut d = read(&off, "a.dxf").unwrap();
    assert!(!sheet(&d));
    d.layouts.last_mut().unwrap().page.plot_transparency = true;
    let on = write(&d, "a.dxf").unwrap();
    assert_eq!(record(&on, "SHEET"), Some(pairs(&[(1071, "1")])));
}

#[test]
fn other_data_of_the_same_application_survives_both_states() {
    let other = [(1000, "kept"), (1002, "{"), (1071, "7"), (1002, "}")];
    let mut source = ON.to_vec();
    source.extend(other);
    let mut d = read(&with_layout_groups("SHEET", &source), "a.dxf").unwrap();
    assert!(sheet(&d));
    let mut all = pairs(&[(1071, "1")]);
    all.extend(pairs(&other));
    assert_eq!(record(&write(&d, "a.dxf").unwrap(), "SHEET"), Some(all.clone()));
    d.layouts.last_mut().unwrap().page.plot_transparency = false;
    let off = write(&d, "a.dxf").unwrap();
    assert_eq!(record(&off, "SHEET"), Some(pairs(&other)));
    assert_eq!(registered(&off), 1);
    let mut d = read(&off, "a.dxf").unwrap();
    assert!(!sheet(&d), "a number inside a list is not the option");
    d.layouts.last_mut().unwrap().page.plot_transparency = true;
    assert_eq!(record(&write(&d, "a.dxf").unwrap(), "SHEET"), Some(all));
}

#[test]
fn a_drawing_without_plot_transparency_is_saved_without_a_trace_of_it() {
    let first = write(&drawing(), "a.dxf").unwrap();
    let second = write(&read(&first, "a.dxf").unwrap(), "a.dxf").unwrap();
    for saved in [first, second] {
        assert!(!String::from_utf8(saved).unwrap().contains(APP));
    }
}

#[test]
fn a_plot_with_the_option_off_is_the_plot_of_a_drawing_without_the_data() {
    let mut d = drawing();
    let space = Space::Paper("SHEET".to_string());
    let v = |x, y| Vec3::new(x, y, 0.0);
    let faint = Common { transparency: Transparency::Percent(90), ..Common::default() };
    let corners = [v(1.0, 1.0), v(5.0, 1.0), v(1.0, 4.0), v(5.0, 4.0)];
    d.add(&space, faint, EntityKind::Solid(Solid { corners })).unwrap();
    let plain = read(&write(&d, "a.dxf").unwrap(), "a.dxf").unwrap();
    let on = read(&added_to(&d, "SHEET", &ON), "a.dxf").unwrap();
    assert!(sheet(&on));
    let plot = |d: &Drawing, options: serde_json::Value| cadcraft_io::pdf::plot(d, &space, &options).unwrap();
    let as_before = plot(&plain, serde_json::json!({"compress": false}));
    assert_eq!(plot(&on, serde_json::json!({"compress": false, "plotTransparency": false})), as_before);
    assert_ne!(plot(&on, serde_json::json!({"compress": false})), as_before, "the saved option is used");
}

// The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526); DXF still works.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod dwg {
    use super::*;
    use acadrust::xdata::XDataValue;

    /// The `PLOTTRANSPARENCY` values on each layout of a DWG, read without CADCraft.
    fn stored(dwg: &[u8]) -> Vec<(String, Option<Vec<XDataValue>>)> {
        let doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(dwg.to_vec())).read().unwrap();
        let mut out: Vec<_> = doc
            .objects
            .iter()
            .filter_map(|(handle, object)| match object {
                acadrust::objects::ObjectType::Layout(l) => {
                    let values = doc.object_xdata(*handle).and_then(|x| x.get_record(APP)).map(|r| r.values.clone());
                    Some((l.name.clone(), values))
                }
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    #[test]
    fn plot_transparency_survives_a_dwg_save_in_both_states() {
        cadcraft_io::dwg_worker::allow_in_process();
        let mut d = drawing();
        d.layouts.last_mut().unwrap().page.plot_transparency = true;
        let on = write(&d, "a.dwg").unwrap();
        assert_eq!(stored(&on), [("Model".to_string(), None), ("SHEET".to_string(), Some(vec![XDataValue::Integer32(1)]))]);
        let mut back = read(&on, "a.dwg").unwrap();
        assert!(sheet(&back));
        assert!(!model(&back));
        back.layouts.last_mut().unwrap().page.plot_transparency = false;
        let off = write(&back, "a.dwg").unwrap();
        assert_eq!(stored(&off), [("Model".to_string(), None), ("SHEET".to_string(), None)]);
        assert!(!sheet(&read(&off, "a.dwg").unwrap()));
    }
}
