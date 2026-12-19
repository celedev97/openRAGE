//! Writes metadata resources (`.ymap`, `.ytyp`, some `.ymt`) from their XML,
//! in memory, and checks that they read back as written.

use openrage_app::rdr2::metadata::from_xml;
use rage_formats::meta::write_rdr2::{object_ids, whole_xml};
use rage_resource::Resource;
use rage_rpf::Rpf8;
use rage_rpf::rpf8::{Entry, parse_resource_file};

type Checked<T> = Result<T, String>;

/// The `id` of the object added to maps.
const NEW_ID: u64 = 0x0123_4567_89AB_CDEF;

pub(crate) fn check_entry(rpf: &Rpf8, e: &Entry) -> Checked<()> {
    check(&rpf.resource_file(e).map_err(|x| x.to_string())?)
}

fn check(file: &[u8]) -> Checked<()> {
    let res = parse_resource_file(file).ok_or("not a resource")?;
    let xml = whole_xml(&res).map_err(|x| x.to_string())?;
    let ids = object_ids(&res).map_err(|x| x.to_string())?;
    let same = written(file, &xml)?;
    if object_ids(&same).map_err(|x| x.to_string())? != ids {
        return Err("the list of object ids changed".into());
    }
    if let Some(edited) = crate::cmd::rdr2::with_changed_number(&xml) {
        written(file, &edited).map_err(|x| format!("a number changed: {x}"))?;
    }
    if let Some(edited) = with_added_object(&xml) {
        let new = written(file, &edited).map_err(|x| format!("an object added: {x}"))?;
        let listed = object_ids(&new).map_err(|x| x.to_string())?;
        if !ids.is_empty() && (listed.len() != ids.len() + 1 || !listed.starts_with(&ids)) {
            return Err("an object added: it is missing in the list of object ids".into());
        }
    }
    Ok(())
}

/// The file written from `xml`, which must read back as `xml`.
fn written(file: &[u8], xml: &str) -> Checked<Resource> {
    let new = from_xml(file, xml).map_err(|x| format!("{x:#}"))?;
    let res = parse_resource_file(&new).ok_or("the written file is no resource")?;
    if whole_xml(&res).map_err(|x| x.to_string())? != xml {
        return Err("the written file reads back differently".into());
    }
    Ok(res)
}

/// The XML of a map with a copy of its first object, under another id, at the end.
fn with_added_object(xml: &str) -> Option<String> {
    let start = xml.find("\n <entities>\n")? + "\n <entities>\n".len();
    let end = xml[start..].find("\n  </Item>\n")? + start + "\n  </Item>\n".len();
    let object = &xml[start..end];
    let id = object.find("<id value=\"")? + "<id value=\"".len();
    let id_end = object[id..].find('"')? + id;
    let close = xml[end..].find(" </entities>\n")? + end;
    let copy = [&object[..id], &NEW_ID.to_string(), &object[id_end..]].concat();
    Some([&xml[..close], &copy, &xml[close..]].concat())
}
