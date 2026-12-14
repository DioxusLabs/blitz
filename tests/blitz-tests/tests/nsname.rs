use blitz_dom::QualName;

#[test]
fn nsname_constructs_and_matches_expanded_names() {
    let html_img = QualName::new(None, "http://www.w3.org/1999/xhtml".into(), "img".into());
    let svg_a = QualName::new(None, "http://www.w3.org/2000/svg".into(), "a".into());
    let src = QualName::new(None, "".into(), "src".into());
    let html_src = QualName::new(None, "http://www.w3.org/1999/xhtml".into(), "src".into());

    assert_eq!(html_img.expanded(), blitz_dom::nsname!(html: "img"));
    assert_eq!(svg_a.expanded(), blitz_dom::nsname!(svg: "a"));
    assert_eq!(src.expanded(), blitz_dom::nsname!("src"));
    assert_ne!(html_src.expanded(), blitz_dom::nsname!("src"));

    let classify = |name: &QualName| match name.expanded() {
        blitz_dom::nsname!(html: "img") => Some("html img"),
        blitz_dom::nsname!(svg: "a") => Some("svg a"),
        blitz_dom::nsname!("src") => Some("src"),
        _ => None,
    };

    assert_eq!(classify(&html_img), Some("html img"));
    assert_eq!(classify(&svg_a), Some("svg a"));
    assert_eq!(classify(&src), Some("src"));
    assert_eq!(classify(&html_src), None);
}
