//! Tree-structure backend: HTML (CSS selector) and XML (XPath), using the
//! underlying DOM tree (ego_tree) for full ancestor-path generation.

use ego_tree::NodeRef;
use scraper::Html;
use scraper::node::Node;

use crate::model::{Location, TextUnit};

const BLOCK_TAGS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "td",
    "th",
    "blockquote",
    "dt",
    "dd",
    "figcaption",
    "caption",
];

fn node_text(node: &NodeRef<Node>) -> String {
    let mut text = String::new();
    collect_text(node, &mut text);
    text
}

fn collect_text(node: &NodeRef<Node>, out: &mut String) {
    match node.value() {
        Node::Text(t) => out.push_str(&t.text),
        _ => {
            for child in node.children() {
                collect_text(&child, out);
            }
        }
    }
}

fn nth_of_type(node: &NodeRef<Node>) -> usize {
    let tag = match node.value() {
        Node::Element(e) => e.name(),
        _ => return 1,
    };
    let mut count = 0;
    if let Some(parent) = node.parent() {
        for child in parent.children() {
            if let Node::Element(e) = child.value() {
                if e.name() == tag {
                    count += 1;
                }
            }
            if child.id() == node.id() {
                break;
            }
        }
    }
    count.max(1)
}

/// CSS selector path: `html > body > div#content > p` (id short-circuits).
fn css_path(node: &NodeRef<Node>) -> String {
    let mut parts = Vec::new();
    let mut cur = Some(node.clone());
    while let Some(e) = cur {
        if let Node::Element(elem) = e.value() {
            let tag = elem.name();
            if let Some(id) = elem.id() {
                if !id.is_empty() {
                    parts.push(format!("#{id}"));
                    break;
                }
            }
            parts.push(format!("{tag}:nth-of-type({})", nth_of_type(&e)));
        }
        cur = e.parent();
    }
    parts.reverse();
    parts.join(" > ")
}

/// XPath: `/root/title[1]`.
fn xpath(node: &NodeRef<Node>) -> String {
    let mut parts = Vec::new();
    let mut cur = Some(node.clone());
    while let Some(e) = cur {
        if let Node::Element(elem) = e.value() {
            let tag = elem.name();
            if tag.starts_with('#') {
                cur = e.parent();
                continue;
            }
            parts.push(format!("{tag}[{}]", nth_of_type(&e)));
        }
        cur = e.parent();
    }
    parts.reverse();
    format!("/{}", parts.join("/"))
}

fn walk(node: &NodeRef<Node>, units: &mut Vec<TextUnit>, order: &mut i32, xml_mode: bool) {
    if xml_mode {
        if let Node::Element(_) = node.value() {
            let has_elem_child = node
                .children()
                .any(|c| matches!(c.value(), Node::Element(_)));
            if has_elem_child {
                for child in node.children() {
                    walk(&child, units, order, xml_mode);
                }
                return;
            }
            let text = node_text(node).trim().to_string();
            if !text.is_empty() {
                units.push(TextUnit::new(text, Location::Selector(xpath(node)), *order));
                *order += 1;
            }
        } else {
            for child in node.children() {
                walk(&child, units, order, xml_mode);
            }
        }
        return;
    }

    let is_block = matches!(node.value(), Node::Element(e) if BLOCK_TAGS.contains(&e.name()));
    if is_block {
        let text = node_text(node).trim().to_string();
        if !text.is_empty() {
            units.push(TextUnit::new(
                text,
                Location::Selector(css_path(node)),
                *order,
            ));
            *order += 1;
        }
        return;
    }
    for child in node.children() {
        walk(&child, units, order, xml_mode);
    }
}

/// HTML document; each block located by a full CSS selector path.
pub fn from_html(html: &str) -> Vec<TextUnit> {
    let document = Html::parse_document(html);
    let mut units = Vec::new();
    let mut order = 0;
    let root = document.tree.root();
    walk(&root, &mut units, &mut order, false);
    units
}

/// XML document; each leaf element located by an XPath.
pub fn from_xml(xml: &str) -> Vec<TextUnit> {
    let document = Html::parse_document(xml);
    let mut units = Vec::new();
    let mut order = 0;
    let root = document.tree.root();
    walk(&root, &mut units, &mut order, true);
    units
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_html_full_css_path() {
        let units = from_html("<div id='content'><p>Hello world</p></div>");
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].text, "Hello world");
        let Location::Selector(sel) = &units[0].location else {
            panic!()
        };
        assert!(sel.contains("#content"));
        assert!(sel.contains("p"));
    }

    #[test]
    fn from_html_skips_script() {
        let units = from_html("<p>Visible</p><script>var x=1;</script>");
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].text, "Visible");
    }

    #[test]
    fn from_xml_xpath() {
        let units = from_xml(
            "<root><head1>Doc</head1><items><cell1>One</cell1><cell1>Two</cell1></items></root>",
        );
        assert_eq!(units.len(), 3);
        assert_eq!(units[0].text, "Doc");
        assert_eq!(units[1].text, "One");
        assert_eq!(units[2].text, "Two");
        let Location::Selector(s0) = &units[0].location else {
            panic!()
        };
        assert!(s0.contains("head1"));
    }
}
