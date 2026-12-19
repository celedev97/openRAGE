use super::*;

const LIST: &str = "<A>\n\t<P id=\"1\">\n\t\t<I k=\"a\">one</I>\n\t\t<I k=\"b\">two<N>x</N></I>\n\t\t<I>three</I>\n\t</P>\n\t<P id=\"2\"/>\n</A>";

fn texts(doc: &Document<'_>, xpath: &str) -> Vec<String> {
    select(doc, xpath).unwrap().iter().map(|n| string_value(*n)).collect()
}

fn select_error(xpath: &str) -> String {
    let doc = Document::parse(LIST).unwrap();
    select(&doc, xpath).unwrap_err().to_string()
}

fn add(text: &str, xpath: &str, append: Append, content: &str) -> String {
    apply(text, &XmlCmd::Add { xpath: xpath.into(), append, content: content.into() }).unwrap()
}

#[test]
fn separators_inside_quotes_and_brackets_do_not_split() {
    assert_eq!(split_outside("a/b[c/d]/'e/f'/g", '/'), ["a", "b[c/d]", "'e/f'", "g"]);
    assert_eq!(split_outside("contains(a, 'x,y'), z", ','), ["contains(a, 'x,y')", " z"]);
    assert_eq!(split_outside("", '/'), [""]);
}

#[test]
fn only_a_matching_pair_of_quotes_is_a_string() {
    assert_eq!(unquote(" 'a b' "), Some("a b"));
    assert_eq!(unquote("\"x\""), Some("x"));
    assert_eq!(unquote("''"), Some(""));
    assert_eq!(unquote("'"), None);
    assert_eq!(unquote("'a\""), None);
    assert_eq!(unquote("abc"), None);
    assert_eq!(unquote(""), None);
}

#[test]
fn the_closing_bracket_skips_nested_ones_and_quotes() {
    assert_eq!(closing_bracket("a]b"), Some(1));
    assert_eq!(closing_bracket("a[b]c]d"), Some(5));
    assert_eq!(closing_bracket("'a]'b]"), Some(5));
    assert_eq!(closing_bracket("abc"), None);
}

#[test]
fn predicates_test_attributes_children_and_text() {
    let doc = Document::parse(LIST).unwrap();
    assert_eq!(texts(&doc, "/A/P/I[@k='b']"), ["twox"]);
    assert_eq!(texts(&doc, "/A/P/I[@k]"), ["one", "twox"]);
    assert_eq!(texts(&doc, "/A/P/I[@k!='a']"), ["twox"], "a node without the attribute is not selected");
    assert_eq!(texts(&doc, "/A/P/I[N]"), ["twox"]);
    assert_eq!(texts(&doc, "/A/P/I[N='x']"), ["twox"]);
    assert_eq!(texts(&doc, "/A/P/I[text()='two']"), ["twox"]);
    assert_eq!(texts(&doc, "/A/P/I[.=' three ']"), ["three"], "surrounding space does not matter");
    assert_eq!(texts(&doc, "/A/P/I[starts-with(., 'th')]"), ["three"]);
    assert_eq!(texts(&doc, "/A/P/I[contains(@k, 'b')]"), ["twox"]);
    assert_eq!(texts(&doc, "/A/P/I[.=three]"), ["three"], "an unquoted value is taken as it is");
    assert_eq!(texts(&doc, "/A/P/I[@k='a'][1]"), ["one"]);
}

#[test]
fn positions_outside_the_matches_select_nothing() {
    let doc = Document::parse(LIST).unwrap();
    assert!(select(&doc, "/A/P/I[0]").unwrap().is_empty());
    assert!(select(&doc, "/A/P/I[4]").unwrap().is_empty());
    assert_eq!(texts(&doc, "/A/P/I[3]"), ["three"]);
}

#[test]
fn steps_walk_down_up_and_across() {
    let doc = Document::parse(LIST).unwrap();
    assert_eq!(select(&doc, "/A/*").unwrap().len(), 2);
    assert_eq!(select(&doc, "//I").unwrap().len(), 3);
    assert_eq!(select(&doc, "/A//N").unwrap().len(), 1);
    assert_eq!(select(&doc, "/A/P/I/N/..").unwrap().len(), 1);
    assert_eq!(select(&doc, "/A/P/.").unwrap().len(), 2);
    assert_eq!(select(&doc, "P/I").unwrap().len(), 3, "relative to the root element");
    assert!(select(&doc, "/A/Q").unwrap().is_empty());
    assert!(select(&doc, "/B").unwrap().is_empty());
}

#[test]
fn a_damaged_xpath_is_an_error() {
    assert_eq!(select_error("/A/P[1"), "unbalanced [ ] in XPath");
    assert_eq!(select_error("/A/P/I[contains(.)]"), "cannot parse predicate [contains(.)]");
    assert_eq!(select_error("/A/P/I[contains(., two)]"), "expected a quoted string in [contains(., two)]");
}

/// The text after one command, unchanged when it was skipped.
fn apply(text: &str, cmd: &XmlCmd) -> Result<String> {
    apply_all(text, std::slice::from_ref(cmd)).map(|(text, _)| text)
}

#[test]
fn only_an_addition_needs_its_place() {
    let nothing = || "/A/Q".to_owned();
    let remove = XmlCmd::Remove { xpath: nothing() };
    let skipped = [remove, XmlCmd::Replace { xpath: nothing(), content: "<Q/>".into() }];
    let (text, notes) = apply_all(LIST, &skipped).unwrap();
    assert_eq!(text, LIST);
    assert_eq!(notes, ["nothing to replace at /A/Q; skipped", "1 entry to remove not there; nothing to do"]);
    let add = XmlCmd::Add { xpath: nothing(), append: Append::Last, content: "<I/>".into() };
    assert_eq!(apply(LIST, &add).unwrap_err().to_string(), "XPath /A/Q selects nothing");
    let error = apply("<A>", &XmlCmd::Remove { xpath: "/A".into() }).unwrap_err();
    assert_eq!(error.to_string(), "the target file is not valid XML");
}

#[test]
fn an_edit_that_breaks_the_document_is_refused() {
    let error = apply(LIST, &XmlCmd::Replace { xpath: "/A/P[2]".into(), content: "<P".into() }).unwrap_err();
    assert_eq!(error.to_string(), "the edit would produce invalid XML");
}

#[test]
fn the_first_match_is_the_one_edited() {
    let out = apply(LIST, &XmlCmd::Replace { xpath: "/A/P/I".into(), content: "<I>new</I>".into() }).unwrap();
    assert!(out.contains("\t\t<I>new</I>\n\t\t<I k=\"b\">"), "{out}");
    assert_eq!(out.matches("<I").count(), 3);
}

#[test]
fn an_empty_element_with_a_tricky_attribute_is_opened() {
    let text = "<A>\n  <P note=\"a>b/c\"/>\n</A>";
    assert_eq!(add(text, "/A/P", Append::Last, "<I>1</I>"), "<A>\n  <P note=\"a>b/c\">\n    <I>1</I>\n  </P>\n</A>");
    assert_eq!(add(text, "/A/P", Append::First, "<I>1</I>"), "<A>\n  <P note=\"a>b/c\">\n    <I>1</I>\n  </P>\n</A>");
}

#[test]
fn children_are_indented_with_tabs_when_the_file_uses_them() {
    assert_eq!(add("<A>\n\t<P></P>\n</A>", "/A/P", Append::Last, "<I>x</I>"), "<A>\n\t<P>\n\t\t<I>x</I>\n\t</P>\n</A>");
}

#[test]
fn an_element_on_one_line_gets_its_new_child_on_a_line_of_its_own() {
    assert_eq!(add("<A><P><I>1</I></P></A>", "/A/P", Append::Last, "<I>2</I>"), "<A><P><I>1</I>\n  <I>2</I>\n</P></A>");
}

#[test]
fn inline_elements_get_inline_neighbours() {
    let inline = "<A><I>1</I><I>2</I></A>";
    assert_eq!(add(inline, "//I[2]", Append::Before, "<X/>"), "<A><I>1</I><X/><I>2</I></A>");
    assert_eq!(add(inline, "//I[2]", Append::After, "<X/>"), "<A><I>1</I><I>2</I><X/></A>");
    assert_eq!(add(inline, "//I[1]", Append::After, "<X/>"), "<A><I>1</I><X/><I>2</I></A>");
    let tail = "<A>\n  <I>1</I> <!-- c -->\n</A>";
    assert_eq!(add(tail, "//I", Append::After, "<X/>"), "<A>\n  <I>1</I><X/> <!-- c -->\n</A>");
}

#[test]
fn windows_line_endings_are_kept() {
    let text = "<A>\r\n  <I>1</I>\r\n</A>\r\n";
    assert_eq!(add(text, "/A", Append::Last, "<I>2</I>"), "<A>\r\n  <I>1</I>\r\n  <I>2</I>\r\n</A>\r\n");
    assert_eq!(add(text, "/A/I", Append::Before, "<I>0</I>"), "<A>\r\n  <I>0</I>\r\n  <I>1</I>\r\n</A>\r\n");
    let removed = apply(text, &XmlCmd::Remove { xpath: "/A/I".into() }).unwrap();
    assert_eq!(removed, "<A>\r\n</A>\r\n");
}

#[test]
fn a_replacement_of_several_lines_is_indented_like_the_original() {
    let out =
        apply(LIST, &XmlCmd::Replace { xpath: "/A/P[1]".into(), content: "<P>\n  <I>9</I>\n</P>".into() }).unwrap();
    assert!(out.starts_with("<A>\n\t<P>\n\t  <I>9</I>\n\t</P>\n\t<P id=\"2\"/>"), "{out}");
}

#[test]
fn removing_an_inline_element_leaves_its_line() {
    let out = apply("<A><I>1</I><I>2</I></A>", &XmlCmd::Remove { xpath: "//I[1]".into() }).unwrap();
    assert_eq!(out, "<A><I>2</I></A>");
    let out = apply("<A>\n  <I>1</I> <I>2</I>\n</A>", &XmlCmd::Remove { xpath: "//I[1]".into() }).unwrap();
    assert_eq!(out, "<A>\n   <I>2</I>\n</A>");
}

#[test]
fn the_root_element_can_be_replaced() {
    let out = apply("<A>\n</A>", &XmlCmd::Replace { xpath: "/A".into(), content: "<B/>".into() }).unwrap();
    assert_eq!(out, "<B/>");
}
