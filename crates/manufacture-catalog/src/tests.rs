//! The catalogue's tests, on small inputs written for them (never a maker's real file).

use super::*;

fn close(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 0.001)
}

fn field_line(name: &str, value: &str) -> String {
    format!("{name};1;{value};CAPTION;x;\n")
}

fn text_field(name: &str, text: &str) -> String {
    format!("{name};2;;CAPTION;x;\nBEGIN_STRING; 2;;\n:{text}\nEND_STRING\n")
}

/// A corner-radius tool with a neck, in inches.
fn etl_necked() -> String {
    let mut s = String::from("BEGIN_OPERATION; 1;\n");
    s += &text_field("ToolID", "953610-C3");
    s += &text_field("Comment", "0.1562\" (5/32) DIA X 0.0200 CORNER RADIUS X 0.234\" LOC X 0.750\" REACH, 3 FL, ALTIN COATED");
    for (n, v) in [
        ("ToolUnit", "70"),
        ("ToolStyle", "7"),
        ("ToolDiameter", "0.1562"),
        ("ToolRadius", "0.02"),
        ("CuttingLength", "0.234"),
        ("OverallLength", "3"),
        ("NumberOfFlutes", "3"),
        ("ShankTopDiameter", "0.1875"),
        ("ShankType", "1"),
        ("ShankDiameter", "0.152"),
        ("ShankBottomLength", "0.75"),
        ("ToolLength", "999"),
    ] {
        s += &field_line(n, v);
    }
    s += "BEGIN_CUSTOM_GEO;\nToolDiameter;1;55;CAPTION;x;\nEND_CUSTOM_GEO;\nBEGIN_PROCESS; 4;\nEND_OPERATION;\n";
    s
}

#[test]
fn etl_reads_a_necked_corner_radius_tool_in_inches() {
    let read = read_etl(&etl_necked(), "Harvey Tool", "Aluminum").unwrap();
    assert!(read.skipped.is_empty(), "{:?}", read.skipped);
    let t = read.items.first().unwrap();
    assert_eq!(t.edp, "953610-C3");
    assert_eq!(t.kind, Kind::CornerRadius);
    assert_eq!(t.units, Units::Inch);
    assert_eq!(t.group, "Aluminum");
    assert!(close(Some(t.diameter), 3.967));
    assert!(close(t.corner_radius, 0.508));
    assert!(close(t.length_of_cut, 5.944));
    assert!(close(t.reach, 19.05));
    assert!(close(t.neck_diameter, 3.861));
    assert!(close(t.shank_diameter, 4.763));
    assert!(close(t.overall_length, 76.2));
    assert_eq!(t.flutes, Some(3));
    assert_eq!(t.coating.as_deref(), Some("ALTIN"));
    assert_eq!(t.sources, vec![Source::Esprit]);
}

#[test]
fn etl_block_with_no_begin_line_after_an_end_is_read() {
    let mut s = String::from("Header;1;0;CAPTION;x;\n");
    s += &etl_necked();
    // The defect: no BEGIN_OPERATION before this block.
    s += &text_field("ToolID", "24110");
    s += &text_field("Comment", "0.0100\" DIA X 0.030\" LOC, 45° HELIX, UNCOATED");
    s += &field_line("ToolUnit", "70");
    s += &field_line("ToolStyle", "1");
    s += &field_line("ToolDiameter", "0.01");
    s += &field_line("ShankType", "1");
    s += &field_line("ShankDiameter", "0.2");
    s += &field_line("ShankBottomLength", "0.5");
    s += &field_line("ShankTopDiameter", "0.125");
    s += &field_line("CuttingLength", "0.03");
    s += "END_OPERATION;\n";
    let read = read_etl(&s, "Harvey Tool", "Micro").unwrap();
    assert_eq!(read.items.len(), 2, "{:?}", read.skipped);
    let t = read.items.get(1).unwrap();
    assert_eq!(t.edp, "24110");
    assert_eq!(t.kind, Kind::Flat);
    assert!(close(Some(t.diameter), 0.254));
    // The "neck" is wider than the shank: no neck.
    assert_eq!(t.neck_diameter, None);
    assert_eq!(t.reach, None);
    assert!(close(t.helix_angle, 45.0));
    assert_eq!(t.coating.as_deref(), Some("Uncoated"));
}

#[test]
fn etl_corner_chamfer_tapered_and_mm_tools() {
    let block = |fields: &[(&str, &str)], id: &str, comment: &str| {
        let mut s = String::from("BEGIN_OPERATION;\n");
        s += &text_field("ToolID", id);
        s += &text_field("Comment", comment);
        for (n, v) in fields {
            s += &field_line(n, v);
        }
        s + "END_OPERATION;\n"
    };
    let mut s = block(
        &[("ToolUnit", "70"), ("ToolStyle", "7"), ("ToolDiameter", "0.25"), ("ToolRadius", "0.01"), ("ShankAngle", "45")],
        "805016",
        "0.2500\" (1/4) DIA X 0.010 CORNER CHAMFER, AlTiN Nano",
    );
    s += &block(
        &[("ToolUnit", "70"), ("ToolStyle", "10"), ("ToolDiameter", "0.03"), ("TaperAngle", "5"), ("ToolRadius", "0.015")],
        "32630-C6",
        "0.0300 DIA X 5 DEG TAPERED BALL",
    );
    s += &block(
        &[
            ("ToolUnit", "71"),
            ("ToolStyle", "7"),
            ("ToolDiameter", "1.0"),
            ("ToolRadius", "0.2"),
            ("CuttingLength", "1.5"),
            ("ShankType", "1"),
            ("ShankDiameter", "0.96"),
            ("ShankBottomLength", "10"),
            ("ShankTopDiameter", "4"),
        ],
        "685322-C4",
        "1.000 MM DIA X 0.200 MM CORNER RADIUS",
    );
    s += &block(&[("ToolUnit", "70"), ("ToolStyle", "10"), ("ToolDiameter", "0.1")], "T1", "TAPERED END MILL");
    let read = read_etl(&s, "Harvey Tool", "").unwrap();
    assert!(read.skipped.is_empty(), "{:?}", read.skipped);
    let [chamfer, tapered, metric, plain_taper] = read.items.as_slice() else { panic!("{:?}", read.items) };
    assert_eq!(chamfer.kind, Kind::CornerChamfer);
    assert!(close(Some(chamfer.diameter), 6.35));
    assert!(close(chamfer.chamfer_leg, 0.254));
    assert_eq!(chamfer.corner_radius, None);
    assert!(close(chamfer.included_angle, 90.0));
    // Two words that don't end in COATED are not a grade.
    assert_eq!(chamfer.coating, None);
    assert_eq!(tapered.kind, Kind::TaperedBall);
    assert!(close(Some(tapered.diameter), 0.762));
    assert!(close(tapered.taper_angle, 5.0));
    assert_eq!(tapered.corner_radius, None);
    assert_eq!(metric.units, Units::Mm);
    assert!(close(Some(metric.diameter), 1.0));
    assert!(close(metric.corner_radius, 0.2));
    assert!(close(metric.reach, 10.0));
    assert!(close(metric.neck_diameter, 0.96));
    assert_eq!(plain_taper.kind, Kind::TaperedFlat);
}

#[test]
fn etl_run_together_end_marker_closes_its_skipped_block() {
    // Some real files run end markers together with no line break.
    let first = etl_necked().replace(
        "BEGIN_CUSTOM_GEO;\nToolDiameter;1;55;CAPTION;x;\nEND_CUSTOM_GEO;\n",
        "BEGIN_CUSTOM_GEO;\nBEGIN_CUSTOM_GEO_ITEM;\nx;1;2;CAPTION;\nEND_CUSTOM_GEO_ITEMEND_CUSTOM_GEO;\n",
    );
    assert!(first.contains("ITEMEND_CUSTOM_GEO"));
    let s = first + &etl_necked().replace("953610-C3", "SECOND");
    let read = read_etl(&s, "Harvey Tool", "").unwrap();
    assert_eq!(read.items.len(), 2, "{:?}", read.skipped);
    assert_eq!(read.items.get(1).unwrap().edp, "SECOND");
}

#[test]
fn etl_bad_tool_is_skipped_and_reading_goes_on() {
    let mut s = String::from("BEGIN_OPERATION;\n");
    s += &text_field("ToolID", "BAD1");
    s += &field_line("ToolUnit", "70");
    s += &field_line("ToolDiameter", "abc");
    s += "END_OPERATION;\nBEGIN_OPERATION;\n";
    s += &text_field("ToolID", "BAD2");
    s += &field_line("ToolUnit", "71");
    s += &field_line("ToolStyle", "7");
    s += &field_line("ToolDiameter", "2");
    s += &field_line("ToolRadius", "1.5");
    s += "END_OPERATION;\nBEGIN_OPERATION;\n";
    s += &text_field("ToolID", "BAD3");
    s += &field_line("ToolUnit", "72");
    s += &field_line("ToolDiameter", "2");
    s += "END_OPERATION;\n";
    s += &etl_necked();
    let read = read_etl(&s, "Harvey", "").unwrap();
    assert_eq!(read.items.len(), 1);
    assert_eq!(read.skipped.len(), 3);
    assert!(read.skipped.iter().any(|k| k.reason.contains("not a number")));
    assert!(read.skipped.iter().any(|k| k.reason.contains("corner radius")));
    assert!(read.skipped.iter().any(|k| k.reason.contains("ToolUnit")));
}

fn fusion_doc(tools: &str) -> String {
    format!("{{\"data\": [{tools}], \"version\": 1}}")
}

#[test]
fn fusion_reads_types_necks_and_fixes() {
    let doc = fusion_doc(
        r#"
        {"type": "bull nose end mill", "product-id": "953610-C3", "vendor": "HARVEY TOOL", "unit": "inches",
         "description": "0.1562\" DIA, 45 DEG HELIX, ALTIN COATED", "product-link": "https://example.invalid/953610",
         "geometry": {"DC": 0.1562, "RE": 0.02, "LCF": 0.234, "OAL": 3, "SFDM": 0.1875, "NOF": 3, "LB": 1.1},
         "shaft": {"segments": [
            {"height": 0.516, "lower-diameter": 0.152, "upper-diameter": 0.152},
            {"height": 0.016, "lower-diameter": 0.152, "upper-diameter": 0.1875},
            {"height": 1.0, "lower-diameter": 0.1875, "upper-diameter": 0.1875}]},
         "start-values": {"presets": [{"n": 99999}]}},
        {"type": "tapered mill", "tapered-type": "tapered_ball", "product-id": "32630-C6", "vendor": "Harvey Tool",
         "unit": "inches", "description": "0.0300 DIA X 5 DEG TAPERED BALL",
         "geometry": {"DC": 0.05, "TA": 5, "tip-diameter": 0.03, "SFDM": 0.125, "LCF": 0.2},
         "shaft": {"segments": [{"height": 1, "lower-diameter": 0.06, "upper-diameter": 0.06}]}},
        {"type": "flat end mill", "product-id": "805016", "vendor": "Harvey Tool", "unit": "inches",
         "description": "0.2500\" DIA X 0.010 CORNER CHAMFER X 90 DEG INCLUDED", "geometry": {"DC": 0.25}},
        {"type": "spot drill", "product-id": "R1", "vendor": "Harvey Tool", "unit": "millimeters",
         "description": "DIAMOND CUT END MILL", "geometry": {"DC": 3, "SIG": 90}},
        {"type": "spot drill", "product-id": "S1", "vendor": "Harvey Tool", "unit": "millimeters",
         "description": "SPOT DRILL", "geometry": {"DC": 3, "SIG": 120}},
        {"type": "chamfer mill", "product-id": "C1", "vendor": "Harvey Tool", "unit": "millimeters",
         "description": "CHAMFER MILL", "geometry": {"DC": 6, "TA": 45, "tip-diameter": 0.5}},
        {"type": "flat end mill", "product-id": "CONE", "vendor": "Harvey Tool", "unit": "millimeters",
         "description": "", "geometry": {"DC": 2, "LCF": 3, "SFDM": 6},
         "shaft": {"segments": [{"height": 4, "lower-diameter": 2, "upper-diameter": 6}]}},
        {"type": "holder", "product-id": "H1"},
        {"type": "flat end mill", "product-id": "NOUNIT", "vendor": "Harvey Tool", "geometry": {"DC": 2}}
        "#,
    );
    let read = read_fusion(&doc, "Aluminum").unwrap();
    assert_eq!(read.items.len(), 7, "{:?}", read.skipped);
    assert_eq!(read.skipped.len(), 1);
    assert_eq!(read.skipped.first().unwrap().edp.as_deref(), Some("NOUNIT"));
    let get = |id: &str| read.items.iter().find(|t| t.edp == id).unwrap();
    let t = get("953610-C3");
    assert_eq!(t.kind, Kind::CornerRadius);
    assert_eq!(t.maker, "HARVEY TOOL");
    assert!(close(t.neck_diameter, 3.861));
    assert!(close(t.reach, 19.05)); // 0.234 + 0.516 inch: the cone to the shank is not reach
    assert!(close(t.helix_angle, 45.0));
    assert_eq!(t.product_link.as_deref(), Some("https://example.invalid/953610"));
    let t = get("32630-C6");
    assert_eq!(t.kind, Kind::TaperedBall);
    assert!(close(Some(t.diameter), 0.762));
    assert!(close(t.taper_angle, 5.0));
    assert_eq!(t.neck_diameter, None);
    let t = get("805016");
    assert_eq!(t.kind, Kind::CornerChamfer);
    assert!(close(t.chamfer_leg, 0.254));
    assert!(close(t.included_angle, 90.0));
    assert_eq!(get("R1").kind, Kind::Other);
    assert_eq!(get("S1").kind, Kind::SpotDrill);
    assert!(close(get("S1").included_angle, 120.0));
    assert!(close(get("C1").included_angle, 90.0));
    assert!(close(get("C1").tip_diameter, 0.5));
    assert_eq!(get("CONE").neck_diameter, None);
}

#[test]
fn fusion_refuses_what_is_not_a_library() {
    assert!(read_fusion("[1, 2]", "").is_err());
    assert!(read_fusion("{\"data\": 3}", "").is_err());
    assert!(read_fusion("{\"data\": [", "").is_err());
    let deep = "[".repeat(100_000);
    assert!(read_fusion(&deep, "").is_err());
}

const NX_FORMAT: &str = "FORMAT LIBRF ST MATDES DESCR DIA FN FLEN HEI RD COR1 TAPA TSDIA TSLEN HA BRAD LCOR UCOR WRANG CHAMFERLEN RAMP\n";

#[test]
fn nx_reads_rows_units_and_repeats() {
    let mut s = String::from("# a comment\n");
    s += NX_FORMAT;
    s += "DATA | Helical_02015 | 1 | Carbide | 0.1250 DIA X 0.500 REACH, 45° HELIX, ZPLUS COATED | 0.125 | 3 | 0.25 | 0.5 | 0.118 | 0 | 0 | 0.125 | 2.5 | 45 | | | | | | 99\n";
    s += "DATA | Helical_86269 | 94 | Carbide | OVAL MULTI-AXIS | 0.25 | 4 | | 0.75 | 0 | 0.125 | 0 | 0.25 | 2.25 | 30 | 5.0 | 0.15625 | 0.2 | 10 | |\n";
    s += "DATA | Helical_06018 | 5 | Carbide | 90 DEG INCLUDED X 0.015\" TIP DIA CHAMFER MILL | 0.125 | 2 | 0.2 | 0.5 | 0 | 0 | 45 | 0.125 | 1.5 | | | | | | |\n";
    s += "DATA | Helical_HS-401335 | 3 | Carbide | BALL | 0.125 | 2 | 0.25 | 0.5 | 0 | 0.0625 | 0 | 0.125 | 1.5 | | | | | | |\n";
    s += "DATA | Helical_HS-401335 | 96 | Carbide | LENS MULTI-AXIS | 0.125 | 2 | 0.25 | 0.5 | 0 | 0.0625 | 0 | 0.125 | 1.5 | | | | | | |\n";
    s += "DATA | NoUnderscore | 1 | Carbide | X | 1 | 2 | 1 | 1 | | | | | | | | | | | |\n";
    let read = read_nx(&s, "/libs/IMPERIAL_Helical_EndMills.dat", "End mills").unwrap();
    assert_eq!(read.items.len(), 4, "{:?}", read.skipped);
    assert_eq!(read.skipped.len(), 2);
    assert_eq!(read.repeats.len(), 1);
    let get = |id: &str| read.items.iter().find(|t| t.edp == id).unwrap();
    let t = get("02015");
    assert_eq!(t.maker, "Helical");
    assert_eq!(t.kind, Kind::Flat);
    assert!(close(t.reach, 12.7));
    assert!(close(t.neck_diameter, 2.997));
    assert!(close(t.overall_length, 76.2));
    assert!(close(t.helix_angle, 45.0));
    assert_eq!(t.coating.as_deref(), Some("ZPLUS"));
    let t = get("86269");
    assert_eq!(t.kind, Kind::OvalBarrel);
    assert!(close(t.barrel.profile_radius, 127.0));
    assert!(close(t.barrel.tip_radius, 3.969));
    assert!(close(t.length_of_cut, 19.05)); // HEI stands in for a barrel's length of cut
    assert_eq!(t.corner_radius, None);
    let t = get("06018");
    assert_eq!(t.kind, Kind::ChamferMill);
    assert!(close(t.included_angle, 90.0));
    assert!(close(t.tip_diameter, 0.381));
    let t = get("HS-401335");
    assert_eq!(t.kind, Kind::Ball);
    assert_eq!(t.corner_radius, None);
}

#[test]
fn nx_refuses_data_before_format_and_unknown_units() {
    assert!(read_nx("DATA | Helical_1 | 1\n", "METRIC_x.dat", "").is_err());
    assert!(read_nx(NX_FORMAT, "Helical.dat", "").is_err());
    let metric = format!("{NX_FORMAT}DATA | Helical_1 | 1 | Carbide | SQUARE | 6 | 3 | 12 | 20 | | | | 6 | 30 | | | | | | |\n");
    let read = read_nx(&metric, "METRIC_Helical.dat", "").unwrap();
    let t = read.items.first().unwrap();
    assert_eq!(t.description, "SQUARE"); // DESCR, not MATDES
    assert_eq!(t.units, Units::Mm);
    // A blank DESCR is normal: the tool reads, with no coating.
    let blank = format!("{NX_FORMAT}DATA | Helical_2 | 3 | Carbide | | 6 | 3 | 12 | 20 | | | | 6 | 30 | | | | | | |\n");
    let read = read_nx(&blank, "METRIC_BALL_MILL_NON_INDEXABLE.dat", "").unwrap();
    assert_eq!(read.items.len(), 1, "{:?}", read.skipped);
    assert_eq!(read.items.first().unwrap().coating, None);
    assert!(close(Some(t.diameter), 6.0));
    assert!(close(t.overall_length, 50.0));
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn gdml(inner: &[&str]) -> String {
    let mut s = String::from("<?xml version=\"1.0\"?>\n<!-- library -->\n<gdml><Annotations>\n");
    s += "<Annotation name=\"Tool_1_Name\">ignored</Annotation>\n";
    for (i, doc) in inner.iter().enumerate() {
        s += &format!("<Annotation name=\"#cutter{}\">{}</Annotation>\n", i + 1, escape(doc));
    }
    s + "</Annotations></gdml>\n"
}

const OUTLINE: &str = r#"<Tool nodeName="953610-C3">
  <CutterShape><Solid><Revolve><Contour startPoint="0 0">
    <Line endPoint="0 -1.475"/>
    <Arc endPoint="0.508 -1.9835" arcCenter="0.508 -1.475" arcDirection="CW"/>
    <Line endPoint="5.944 -1.9835"/>
  </Contour></Revolve></Solid></CutterShape>
  <Shape><Solid><Transformation><Translation trans="0 0 5.944"/></Transformation>
    <Revolve><Contour startPoint="0 0"><Line endPoint="0 1.93"/><Line endPoint="13.1 1.93"/></Contour></Revolve>
  </Solid></Shape>
  <Shape><Solid><Revolve><Contour startPoint="19.05 0"><Line endPoint="19.05 12.7"/><Line endPoint="76.2 12.7"/></Contour></Revolve></Solid></Shape>
</Tool>"#;

#[test]
fn gdml_reads_escaped_outlines_mirrored_and_translated() {
    let broken = "<Tool nodeName=\"A&amp;B &bogus; &#65;\"><Shape><Solid><Revolve><Contour startPoint=\"0 0\"><Line endPoint=\"1 1\"/></Contour></Revolve></Solid></Shape></Tool>";
    let read = read_gdml(&gdml(&[OUTLINE, broken, "<NotATool/>"]), "Harvey Tool").unwrap();
    assert_eq!(read.items.len(), 2, "{:?}", read.skipped);
    assert_eq!(read.skipped.len(), 1);
    let o = read.items.first().unwrap();
    assert_eq!(o.edp, "953610-C3");
    let [cutter, neck, shank] = o.solids.as_slice() else { panic!() };
    assert!(cutter.cutting && !neck.cutting && !shank.cutting);
    // Mirrored: radii folded over the axis, the arc turns the other way.
    let Some(OutlineSegment::Arc { end, centre, clockwise }) = cutter.segments.get(1) else { panic!() };
    assert!(!clockwise);
    assert!((end.r - 1.9835).abs() < 1e-9 && (centre.r - 1.475).abs() < 1e-9);
    // The neck shifted along the axis by the translation's third number.
    assert!((neck.segments.get(1).unwrap().end().z - 19.044).abs() < 1e-9);
    // A broken reference stays as written; good ones are decoded.
    assert_eq!(read.items.get(1).unwrap().edp, "A&B &bogus; A");
}

#[test]
fn merge_ranks_fills_records_and_ignores_order() {
    let esprit = read_etl(&etl_necked(), "HARVEY TOOL", "Aluminum").unwrap();
    let fusion = read_fusion(
        &fusion_doc(
            r#"{"type": "bull nose end mill", "product-id": "953610-C3", "vendor": "Harvey Tool", "unit": "inches",
             "description": "x", "product-link": "https://example.invalid/a",
             "geometry": {"DC": 0.1562, "RE": 0.03, "NOF": 4, "LCF": 0.234}},
            {"type": "flat end mill", "product-id": "999", "vendor": "Harvey Tools", "unit": "millimeters",
             "geometry": {"DC": 2}}"#,
        ),
        "",
    )
    .unwrap();
    let outlines = read_gdml(&gdml(&[OUTLINE]), "Harvey").unwrap();
    let copy = read_gdml(&gdml(&[OUTLINE]), "Harvey").unwrap();

    let mut a = Catalogue::new();
    a.add(esprit.clone()).unwrap();
    a.add(fusion.clone()).unwrap();
    a.add_outlines(outlines.clone()).unwrap();
    a.add_outlines(copy.clone()).unwrap();
    let mut b = Catalogue::new();
    b.add_outlines(copy).unwrap();
    b.add(fusion).unwrap();
    b.add_outlines(outlines).unwrap();
    b.add(esprit).unwrap();
    let built = a.build();
    assert_eq!(built, b.build());

    assert_eq!(built.entries.len(), 2);
    let t = built.entries.iter().find(|t| t.edp == "953610-C3").unwrap();
    assert_eq!(t.sources, vec![Source::Esprit, Source::Fusion, Source::Gdml]);
    assert_eq!(t.maker, "HARVEY TOOL");
    assert!(close(t.corner_radius, 0.508)); // ESPRIT's value stands
    assert_eq!(t.product_link.as_deref(), Some("https://example.invalid/a")); // Fusion fills
    // The placeholder shank (radius 12.7) is dropped; cutter and neck stay.
    assert_eq!(t.outline.len(), 2);
    assert_eq!(built.outlines_attached, 1);
    let fields: Vec<&str> = built.disagreements.iter().map(|d| d.field).collect();
    assert_eq!(fields, vec!["corner_radius", "flutes"]);
    let d = built.disagreements.first().unwrap();
    assert_eq!((d.kept_source, d.dropped_source), (Source::Esprit, Source::Fusion));
    assert_eq!((d.kept.as_str(), d.dropped.as_str()), ("0.5080", "0.7620"));
}

#[test]
fn merge_records_repeats_without_letting_them_fill() {
    let mut s = String::from(NX_FORMAT);
    s += "DATA | Helical_1 | 1 | Carbide | SQUARE | 0.125 | 2 | 0.25 | 0.5 | | | | | | | | | | | |\n";
    s += "DATA | Helical_1 | 1 | Carbide | SQUARE | 0.125 | 3 | 0.25 | 0.5 | | | | 0.125 | 1.5 | | | | | | |\n";
    let mut c = Catalogue::new();
    c.add(read_nx(&s, "IMPERIAL_h.dat", "").unwrap()).unwrap();
    let built = c.build();
    let t = built.entries.first().unwrap();
    assert_eq!(t.flutes, Some(2));
    assert_eq!(t.shank_diameter, None);
    let d = built.disagreements.first().unwrap();
    assert_eq!((d.field, d.kept.as_str(), d.dropped.as_str()), ("flutes", "2", "3"));
}

/// A tool listed as a lens barrel and as a ball is the barrel, in a repeat or across files and in
/// either order; the disagreement is recorded with the barrel kept.
#[test]
fn merge_barrel_kind_wins_over_ball() {
    let ball = "DATA | Helical_1 | 3 | Carbide | BALL | 0.125 | 2 | 0.25 | 0.5 | | | | | | | | | | | |\n";
    let lens = "DATA | Helical_1 | 96 | Carbide | LENS MULTI-AXIS | 0.125 | 2 | 0.25 | 0.5 | | | | | | | 2.0 | 0.05 | | | |\n";
    let check = |built: Built| {
        let t = built.entries.first().unwrap();
        assert_eq!(t.kind, Kind::LensBarrel);
        assert!(close(t.barrel.profile_radius, 50.8));
        assert_eq!(built.disagreements.len(), 1, "{:?}", built.disagreements);
        let d = built.disagreements.first().unwrap();
        assert_eq!((d.field, d.kept.as_str(), d.dropped.as_str()), ("kind", "lens_barrel", "ball"));
    };
    for (first, second) in [(ball, lens), (lens, ball)] {
        // One file: the second row is a repeat.
        let mut c = Catalogue::new();
        c.add(read_nx(&format!("{NX_FORMAT}{first}{second}"), "IMPERIAL_h.dat", "").unwrap()).unwrap();
        check(c.build());
        // Two files.
        let mut c = Catalogue::new();
        c.add(read_nx(&format!("{NX_FORMAT}{first}"), "IMPERIAL_a.dat", "").unwrap()).unwrap();
        c.add(read_nx(&format!("{NX_FORMAT}{second}"), "IMPERIAL_b.dat", "").unwrap()).unwrap();
        check(c.build());
    }
}

#[test]
fn maker_keys() {
    assert_eq!(maker_key("HARVEY TOOL"), maker_key("Harvey Tool"));
    assert_eq!(maker_key("Harvey Tools"), "harvey");
    assert_eq!(maker_key("Helical Solutions"), "helical");
    assert_eq!(maker_key("Helical"), "helical");
    assert_eq!(maker_key("Tool"), "tool");
}

#[test]
fn description_rules() {
    let d = Description::read("0.1180\" (3 MM) DIA X 0.250\" SHANK DIA X 0.005 TIP DIA X 0.5 CORNER CHAMFER, 30Â° HELIX, PCD");
    assert!(close(d.diameter, 2.9972));
    assert!(close(d.tip_diameter, 0.127));
    assert!(close(d.corner_chamfer, 12.7));
    assert!(close(d.helix_angle, 30.0));
    assert_eq!(d.coating.as_deref(), Some("PCD"));
    let d = Description::read("1/4 SHANK DIA X 2.000 MM DIA X 3 MM LOC, TiB2 COATED");
    assert!(close(d.diameter, 2.0));
    assert_eq!(d.coating.as_deref(), Some("TiB2"));
    let d = Description::read("SHANK DIA 0.25 X 1/8\" DIA, 3 FL 0.02");
    assert_eq!(d.diameter, None);
    assert_eq!(d.coating, None);
    assert_eq!(Description::read("TAPER MULTI-AXIS").kind, Some(Kind::TaperBarrel));
    assert_eq!(Description::read("LENS MULTI-AXIS BALL").kind, Some(Kind::LensBarrel));
    assert_eq!(Description::read("TAPERED CORNER RADIUS").kind, Some(Kind::TaperedCornerRadius));
    assert_eq!(Description::read("SQUARE END MILL").kind, Some(Kind::Flat));
    assert_eq!(Description::read("MYSTERY").kind, None);
}

#[test]
fn checks_refuse_bad_entries() {
    let ok = CatalogTool::new("m", "e", Kind::Flat, Units::Mm, 6.0, Source::Nx);
    assert!(ok.check().is_ok());
    let bad = [
        CatalogTool { edp: "x".repeat(65), ..ok.clone() },
        CatalogTool { edp: " ".into(), ..ok.clone() },
        CatalogTool { diameter: 0.0, ..ok.clone() },
        CatalogTool { diameter: f64::NAN, ..ok.clone() },
        CatalogTool { overall_length: Some(10_001.0), ..ok.clone() },
        CatalogTool { reach: Some(0.0), ..ok.clone() },
        CatalogTool { corner_radius: Some(3.1), ..ok.clone() },
        CatalogTool { flutes: Some(65), ..ok.clone() },
        CatalogTool { taper_angle: Some(91.0), ..ok.clone() },
        CatalogTool { included_angle: Some(181.0), ..ok.clone() },
        CatalogTool { helix_angle: Some(-1.0), ..ok.clone() },
        CatalogTool { chamfer_leg: Some(-0.1), ..ok.clone() },
    ];
    for t in bad {
        assert!(t.check().is_err(), "{t:?}");
    }
    assert!(CatalogTool { corner_radius: Some(3.0), ..ok }.check().is_ok());
}

#[test]
fn xml_and_json_scanners_bound_depth() {
    let deep = "<a>".repeat(1000);
    assert!(read_gdml(&deep, "m").is_err());
    let read = read_gdml("<a><b></a>", "m");
    assert!(read.is_err());
    let unclosed = read_gdml("<gdml><Annotation name=\"#cutter1\">", "m").unwrap();
    assert_eq!(unclosed.skipped.len(), 1);
}

/// Every prefix and some byte-flips of each sample: never a panic, whatever comes back.
#[test]
fn hostile_text_never_panics() {
    let samples = [
        etl_necked(),
        gdml(&[OUTLINE]),
        fusion_doc(r#"{"type": "flat end mill", "product-id": "1", "unit": "inches", "geometry": {"DC": 1e308, "NOF": 2.5}}"#),
        format!("{NX_FORMAT}DATA | Helical_1 | 1 | Carbide | 1e999 | -5 | 99 |\n"),
    ];
    let junk = ['\u{0}', ';', '|', '<', '>', '"', '&', '{', '}', '[', ']', ':', '\n', 'é', '9', '-'];
    for s in &samples {
        let mut variants: Vec<String> = Vec::new();
        for (i, _) in s.char_indices().step_by(3) {
            variants.push(s.get(..i).unwrap().to_string());
            for j in junk {
                let mut v = s.clone();
                v.insert(i, j);
                variants.push(v);
            }
        }
        for v in variants {
            let _ = read_etl(&v, "m", "g");
            let _ = read_fusion(&v, "g");
            let _ = read_nx(&v, "IMPERIAL_x.dat", "g");
            if let Ok(o) = read_gdml(&v, "m") {
                let mut c = Catalogue::new();
                let _ = c.add_outlines(o);
                let _ = c.build();
            }
        }
    }
}
