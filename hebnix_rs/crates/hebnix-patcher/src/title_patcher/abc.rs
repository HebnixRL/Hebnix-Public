//! Append-only ABC constants and validated title getter overrides.
use super::TitleOverride;
use std::{collections::HashMap, ops::Range};

type Result<T> = std::result::Result<T, String>;
const LIMIT: usize = 1_000_000;
const MARKER: &str = "HEBNIX_TITLE_UPK_V1";

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or("ABC offset overflow")?;
        let value = self.data.get(self.at..end).ok_or("Truncated ABC")?;
        self.at = end;
        Ok(value)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn uint(&mut self) -> Result<u32> {
        let mut value = 0;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            if shift == 28 && byte > 15 {
                return Err("Invalid ABC integer".into());
            }
            value |= ((byte & 127) as u32) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err("Invalid ABC integer".into())
    }
    fn index(&mut self) -> Result<usize> {
        let value = self.uint()? as usize;
        if value > 0x3fff_ffff {
            return Err("Invalid ABC u30".into());
        }
        Ok(value)
    }
    fn count(&mut self) -> Result<usize> {
        let n = self.index()?;
        if n > LIMIT {
            return Err("ABC count exceeds supported limit".into());
        }
        Ok(n)
    }
}
fn put(out: &mut Vec<u8>, mut n: usize) {
    loop {
        let byte = (n & 127) as u8;
        n >>= 7;
        out.push(byte | if n != 0 { 128 } else { 0 });
        if n == 0 {
            break;
        }
    }
}
fn op(out: &mut Vec<u8>, opcode: u8, value: usize) {
    out.push(opcode);
    put(out, value);
}
#[derive(Clone)]
struct Name {
    full: String,
    local: String,
}
#[derive(Clone)]
struct Trait {
    name: usize,
    method: Option<usize>,
    kind: u8,
}
#[derive(Clone)]
struct Method {
    params: Vec<usize>,
    returns: usize,
}
#[derive(Clone)]
struct Class {
    name: usize,
    init: usize,
    fields: Vec<Trait>,
    statics: Vec<Trait>,
}
struct Body {
    id: usize,
    span: Range<usize>,
    code: Range<usize>,
    stack: usize,
    locals: usize,
    init_scope: usize,
    max_scope: usize,
    exceptions: usize,
}
struct Pool<T> {
    span: Range<usize>,
    count: usize,
    entries: usize,
    values: Vec<T>,
}
struct Abc {
    uints: Pool<u32>,
    strings: Pool<String>,
    names: Vec<Name>,
    methods: Vec<Method>,
    classes: Vec<Class>,
    bodies: Vec<Body>,
}

fn traits(r: &mut Reader<'_>) -> Result<Vec<Trait>> {
    let mut out = Vec::new();
    for _ in 0..r.count()? {
        let name = r.index()?;
        let flags = r.byte()?;
        let kind = flags & 15;
        let method = match kind {
            0 | 6 => {
                r.index()?;
                r.index()?;
                if r.index()? != 0 {
                    r.byte()?;
                }
                None
            }
            1..=3 => {
                r.index()?;
                Some(r.index()?)
            }
            4 | 5 => {
                r.index()?;
                r.index()?;
                None
            }
            _ => return Err("Unsupported ABC trait".into()),
        };
        if flags & 64 != 0 {
            for _ in 0..r.count()? {
                r.index()?;
            }
        }
        out.push(Trait { name, method, kind });
    }
    Ok(out)
}
impl Abc {
    fn name(&self, index: usize) -> Result<&Name> {
        self.names
            .get(index)
            .ok_or("Invalid ABC name reference".into())
    }
    fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader { data, at: 0 };
        if r.take(4)? != [16, 0, 46, 0] {
            return Err("Unsupported title ABC version".into());
        }
        for _ in 1..r.count()? {
            r.uint()?;
        }
        let start = r.at;
        let count = r.count()?;
        let entries = r.at;
        let mut uints = vec![0];
        for _ in 1..count {
            uints.push(r.uint()?);
        }
        let uints = Pool {
            span: start..r.at,
            count,
            entries,
            values: uints,
        };
        let doubles = r.count()?.saturating_sub(1);
        r.take(doubles.checked_mul(8).ok_or("ABC double overflow")?)?;
        let start = r.at;
        let count = r.count()?;
        let entries = r.at;
        let mut strings = vec![String::new()];
        for _ in 1..count {
            let size = r.count()?;
            strings.push(
                std::str::from_utf8(r.take(size)?)
                    .map_err(|_| "Invalid ABC UTF-8")?
                    .into(),
            );
        }
        let strings = Pool {
            span: start..r.at,
            count,
            entries,
            values: strings,
        };
        let mut ns = vec![String::new()];
        for _ in 1..r.count()? {
            r.byte()?;
            let index = r.index()?;
            ns.push(
                strings
                    .values
                    .get(index)
                    .ok_or("Invalid namespace string")?
                    .clone(),
            );
        }
        for _ in 1..r.count()? {
            for _ in 0..r.count()? {
                r.index()?;
            }
        }
        let mut names = vec![Name {
            full: String::new(),
            local: String::new(),
        }];
        for _ in 1..r.count()? {
            let (namespace, name) = match r.byte()? {
                0x07 | 0x0d => {
                    let namespace = r.index()?;
                    (Some(namespace), Some(r.index()?))
                }
                0x0f | 0x10 => (None, Some(r.index()?)),
                0x11 | 0x12 => (None, None),
                0x09 | 0x0e => {
                    let name = r.index()?;
                    r.index()?;
                    (None, Some(name))
                }
                0x1b | 0x1c => {
                    r.index()?;
                    (None, None)
                }
                0x1d => {
                    let base = r.index()?;
                    for _ in 0..r.count()? {
                        r.index()?;
                    }
                    names.push(names.get(base).ok_or("Invalid ABC generic name")?.clone());
                    continue;
                }
                _ => return Err("Unsupported ABC multiname".into()),
            };
            let local = name
                .map(|index| {
                    strings
                        .values
                        .get(index)
                        .cloned()
                        .ok_or("Invalid ABC name string")
                })
                .transpose()?
                .unwrap_or_default();
            let namespace = namespace
                .map(|index| ns.get(index).cloned().ok_or("Invalid ABC namespace"))
                .transpose()?
                .unwrap_or_default();
            names.push(Name {
                full: format!("{namespace}:{local}"),
                local,
            });
        }
        let mut methods = Vec::new();
        for _ in 0..r.count()? {
            let params = r.count()?;
            let returns = r.index()?;
            let params = (0..params).map(|_| r.index()).collect::<Result<Vec<_>>>()?;
            r.index()?;
            let flags = r.byte()?;
            if flags & 8 != 0 {
                for _ in 0..r.count()? {
                    r.index()?;
                    r.byte()?;
                }
            }
            if flags & 128 != 0 {
                for _ in &params {
                    r.index()?;
                }
            }
            methods.push(Method { params, returns });
        }
        for _ in 0..r.count()? {
            r.index()?;
            for _ in 0..r.count()?.checked_mul(2).ok_or("Metadata overflow")? {
                r.index()?;
            }
        }
        let mut classes = Vec::new();
        for _ in 0..r.count()? {
            let name = r.index()?;
            r.index()?;
            if r.byte()? & 8 != 0 {
                r.index()?;
            }
            for _ in 0..r.count()? {
                r.index()?;
            }
            let init = r.index()?;
            classes.push(Class {
                name,
                init,
                fields: traits(&mut r)?,
                statics: Vec::new(),
            });
        }
        for class in &mut classes {
            r.index()?;
            class.statics = traits(&mut r)?;
        }
        for _ in 0..r.count()? {
            r.index()?;
            traits(&mut r)?;
        }
        let mut bodies = Vec::new();
        for _ in 0..r.count()? {
            let start = r.at;
            let id = r.index()?;
            let stack = r.index()?;
            let locals = r.index()?;
            let init_scope = r.index()?;
            let max_scope = r.index()?;
            let len = r.index()?;
            let code = r.at..r.at.checked_add(len).ok_or("ABC code overflow")?;
            r.take(len)?;
            let exceptions = r.count()?;
            for _ in 0..exceptions {
                for _ in 0..5 {
                    r.index()?;
                }
            }
            traits(&mut r)?;
            bodies.push(Body {
                id,
                span: start..r.at,
                code,
                stack,
                locals,
                init_scope,
                max_scope,
                exceptions,
            });
        }
        if r.at != data.len() {
            return Err("Unexpected ABC trailer".into());
        }
        Ok(Self {
            uints,
            strings,
            names,
            methods,
            classes,
            bodies,
        })
    }
}
/// Every method body in the ABC, as raw bytes.
pub(super) fn body_bytes(abc: &[u8]) -> Result<Vec<Vec<u8>>> {
    Ok(Abc::parse(abc)?.bodies.iter().map(|body| abc[body.span.clone()].to_vec()).collect())
}
/// Every string the ABC names: classes, members, types and literals.
pub(super) fn strings(abc: &[u8]) -> Result<std::collections::HashSet<String>> {
    Ok(Abc::parse(abc)?.strings.values.into_iter().collect())
}
/// Bodies of `after` that differ from the body at the same position in `before`.
/// None when the two have a different number of bodies.
pub(super) fn changed_bodies(before: &[u8], after: &[u8]) -> Result<Option<Vec<Vec<u8>>>> {
    let (old, new) = (Abc::parse(before)?, Abc::parse(after)?);
    if old.bodies.len() != new.bodies.len() {
        return Ok(None);
    }
    Ok(Some(
        old.bodies
            .iter()
            .zip(&new.bodies)
            .filter(|(old, new)| before[old.span.clone()] != after[new.span.clone()])
            .map(|(_, new)| after[new.span.clone()].to_vec())
            .collect(),
    ))
}
/// True when the ABC carries Titles' bookkeeping string, so a Titles edit is installed.
pub(super) fn has_title_marker(abc: &[u8]) -> Result<bool> {
    Ok(Abc::parse(abc)?.strings.values.iter().any(|value| value == MARKER))
}
/// Title edits append constants and change their own getters. Rank edits
/// change different getters and use existing names and inline constants.
pub(super) fn revert(live: &[u8], before: &[u8], after: &[u8]) -> Result<Option<Vec<u8>>> {
    if before == after || live == before {
        return Ok(None);
    }
    if live == after {
        return Ok(Some(before.to_vec()));
    }
    let (current, old, new) = (Abc::parse(live)?, Abc::parse(before)?, Abc::parse(after)?);
    let header_end = |abc: &Abc, len| abc.bodies.first().map_or(len, |body| body.span.start);
    // A replacement HUD may already lack the previous title patch. Confirm
    // none of the title-owned replacements still match before using it as
    // the new baseline. Another HUD patch may have changed these getters.
    let has_marker = |abc: &Abc| abc.strings.values.iter().any(|value| value == MARKER);
    if !has_marker(&old) && has_marker(&new) && !has_marker(&current)
        && old.bodies.len() == new.bodies.len()
    {
        let by_id: std::collections::HashMap<_, _> =
            current.bodies.iter().map(|body| (body.id, body)).collect();
        if old.bodies.iter().zip(&new.bodies).all(|(old, new)| {
            old.id == new.id
                && (before[old.span.clone()] == after[new.span.clone()]
                    || by_id.get(&old.id).is_some_and(|live_body| {
                        live[live_body.span.clone()] != after[new.span.clone()]
                    }))
        }) {
            return Ok(None);
        }
    }
    let live_header = &live[..header_end(&current, live.len())];
    let old_header = &before[..header_end(&old, before.len())];
    let new_header = &after[..header_end(&new, after.len())];
    let mut output = match select_original(
        live_header,
        old_header,
        new_header,
        "ABC header (including constant pools)",
    ) {
        Ok(header) => header.to_vec(),
        Err(error) => {
            let outside_pools = |header: &[u8], abc: &Abc| {
                [
                    &header[..abc.uints.span.start],
                    &header[abc.uints.span.end..abc.strings.span.start],
                    &header[abc.strings.span.end..],
                ]
                .concat()
            };
            let unchanged = outside_pools(old_header, &old);
            if !new.strings.values.starts_with(&old.strings.values)
                || !current.strings.values.starts_with(&new.strings.values)
                || !new.uints.values.starts_with(&old.uints.values)
                || !current.uints.values.starts_with(&new.uints.values)
                || outside_pools(new_header, &new) != unchanged
                || outside_pools(live_header, &current) != unchanged
                || old.strings.values.iter().any(|value| value == MARKER)
                || current.strings.values.iter().filter(|value| *value == MARKER).count() != 1
            {
                return Err(error);
            }
            let marker = new.strings.values.iter().position(|value| value == MARKER).ok_or(error)?;
            // Keep all indexes stable. Retire the patch's bookkeeping string
            // so the restored getters can be patched again.
            let mut reader = Reader { data: live_header, at: current.strings.entries };
            for _ in 1..marker {
                let len = reader.index()?;
                reader.take(len)?;
            }
            let len = reader.index()?;
            let end = reader.at;
            reader.take(len)?;
            let mut header = live_header.to_vec();
            header[end..reader.at].fill(b'_');
            header
        }
    };

    if current.bodies.len() != old.bodies.len() || current.bodies.len() != new.bodies.len() {
        return Err("Method count changed in shared UI bytecode".into());
    }
    for ((current, old), new) in current.bodies.iter().zip(&old.bodies).zip(&new.bodies) {
        if current.id != old.id || current.id != new.id {
            return Err("Method order changed in shared UI bytecode".into());
        }
        output.extend_from_slice(select_original(
            &live[current.span.clone()],
            &before[old.span.clone()],
            &after[new.span.clone()],
            &format!("ABC method {}", current.id),
        )?);
    }
    if output == live {
        return Ok(None);
    }
    Abc::parse(&output)?;
    Ok(Some(output))
}

pub(super) fn apply_template(live: &[u8], original: &[u8], patched: &[u8]) -> Result<Option<Vec<u8>>> {
    if live == patched {
        return Ok(None);
    }
    if live == original {
        return Ok(Some(patched.to_vec()));
    }
    // A body-only template can share a block with independent method edits.
    // For structural templates, copying bodies between different index tables
    // requires relocating their operands.
    let old = Abc::parse(original)?;
    let new = Abc::parse(patched)?;
    let header = |abc: &Abc, len| abc.bodies.first().map_or(len, |body| body.span.start);
    if original[..header(&old, original.len())] != patched[..header(&new, patched.len())] {
        return Err("The live target ABC differs from the baseline required by this structural hook".into());
    }
    revert(live, patched, original)
}

fn select_original<'a>(
    live: &'a [u8],
    before: &'a [u8],
    after: &[u8],
    section: &str,
) -> Result<&'a [u8]> {
    if before == after || live == before {
        Ok(live)
    } else if live == after {
        Ok(before)
    } else {
        Err(format!("Another edit changed the same UI bytecode in the {section}"))
    }
}

struct Constants<'a> {
    strings: &'a mut Vec<String>,
    uints: &'a mut Vec<u32>,
}
#[derive(Clone, Copy)]
enum TitleIdSource {
    Property(usize),
    Indexed { class: usize, getter: usize },
}
impl Constants<'_> {
    fn string(&mut self, value: &str) -> usize {
        if let Some(index) = self.strings.iter().position(|s| s == value) {
            return index;
        }
        self.strings.push(value.into());
        self.strings.len() - 1
    }
    fn uint(&mut self, value: u32) -> usize {
        if let Some(index) = self.uints.iter().position(|v| *v == value) {
            return index;
        }
        self.uints.push(value);
        self.uints.len() - 1
    }
}
fn branch(out: &mut Vec<u8>, opcode: u8) -> usize {
    out.push(opcode);
    let at = out.len();
    out.extend([0; 3]);
    at
}
fn bind(out: &mut [u8], at: usize, end: usize) -> Result<()> {
    let relative = i32::try_from(end).map_err(|_| "Branch overflow")?
        - i32::try_from(at + 3).map_err(|_| "Branch overflow")?;
    if !(-0x800000..=0x7fffff).contains(&relative) {
        return Err("Title branch too large".into());
    }
    out[at..at + 3].copy_from_slice(&relative.to_le_bytes()[..3]);
    Ok(())
}
fn literal(out: &mut Vec<u8>, field: &str, rule: &TitleOverride, constants: &mut Constants<'_>) {
    if matches!(field, "Text" | "TitleText" | "XPTitle") {
        op(out, 0x2c, constants.string(&rule.text));
    } else {
        op(
            out,
            0x2e,
            constants.uint(if matches!(field, "GlowColor" | "TitleGlowColor") {
                if rule.glow {
                    rule.glow_color.unwrap_or(rule.color)
                } else {
                    0
                }
            } else {
                rule.color
            }),
        );
    }
}
fn skip_debug(r: &mut Reader<'_>) -> Result<()> {
    loop {
        match r.data.get(r.at) {
            Some(0xf0 | 0xf1) => {
                r.byte()?;
                r.index()?;
            }
            Some(0xef) => {
                r.byte()?;
                r.byte()?;
                r.index()?;
                r.byte()?;
                r.index()?;
            }
            _ => break,
        }
    }
    Ok(())
}

fn prologue_len(code: &[u8]) -> Result<usize> {
    let mut r = Reader { data: code, at: 0 };
    skip_debug(&mut r)?;
    match r.byte()? {
        0xd0 => {}                  // getlocal_0
        0x62 if r.index()? == 0 => {} // getlocal 0
        _ => return Err("Unsupported title method prologue".into()),
    }
    skip_debug(&mut r)?;
    if r.byte()? != 0x30 {
        return Err("Unsupported title method prologue".into());
    }
    Ok(r.at)
}

fn modified_xp_title(code: &[u8]) -> bool {
    let mut r = Reader { data: code, at: 0 };
    r.byte().ok() == Some(0xd0)
        && r.byte().ok() == Some(0x66) // getproperty
        && r.index().is_ok()
        && r.byte().ok() == Some(0x2e) // pushuint
        && r.index().is_ok()
        && r.byte().ok() == Some(0x15) // iflt
        && r.take(3).is_ok()
}

fn has_modified_row_xp_title(abc: &Abc, data: &[u8], class: &Class) -> bool {
    class.fields.iter().any(|entry| {
        entry.kind == 2
            && abc.name(entry.name).is_ok_and(|name| name.local == "XPTitle")
            && abc.bodies.iter().any(|body| {
                Some(body.id) == entry.method && modified_xp_title(&data[body.code.clone()])
            })
    })
}

/// Extract only the known straight-line native DataAPI getter expression.
/// Never inline a branch, return, exception handler, or an already patched getter.
fn native_player_value<'a>(
    abc: &Abc,
    data: &'a [u8],
    class: &Class,
    field: &str,
    source: &TitleIdSource,
) -> Result<&'a [u8]> {
    let indexed = matches!(source, TitleIdSource::Indexed { .. });
    let name = if indexed {
        format!("Get{field}")
    } else {
        field.into()
    };
    let entries = if indexed {
        &class.statics
    } else {
        &class.fields
    };
    let method = entries
        .iter()
        .find(|entry| abc.name(entry.name).is_ok_and(|value| value.local == name))
        .and_then(|entry| entry.method)
        .ok_or("Missing native match title getter")?;
    let body = abc
        .bodies
        .iter()
        .find(|body| body.id == method)
        .ok_or("Missing match title getter body")?;
    let code = &data[body.code.clone()];
    let owner = &abc.name(class.name)?.full;
    let start = prologue_len(code).map_err(|error| {
        format!("{error} in {owner}.{name} (starts with {:02x?})", &code[..code.len().min(8)])
    })?;
    let mut r = Reader {
        data: code,
        at: start,
    };
    // Debug builds also put debugline/debug register metadata immediately
    // after pushscope. It is not part of the native getter expression.
    skip_debug(&mut r)?;
    let start = r.at;
    let valid = body.exceptions == 0
        && r.byte()? == 0x60
        && abc.name(r.index()?)?.full == "projectx.api:DataAPI"
        && r.byte()? == 0x2c
        && abc
            .strings
            .values
            .get(r.index()?)
            .is_some_and(|value| value == "PlayerInfo")
        && if indexed {
            r.byte()? == 0xd1
        } else {
            r.byte()? == 0xd0 && r.byte()? == 0x66 && abc.name(r.index()?)?.local == "RowIndex"
        }
        && r.byte()? == 0x2c
        && abc
            .strings
            .values
            .get(r.index()?)
            .is_some_and(|value| value == field)
        && r.byte()? == 0x46
        && abc.name(r.index()?)?.local == "getValue"
        && r.index()? == 3
        && r.byte()? == 0x48
        && r.at == code.len();
    if !valid {
        return Err(format!(
            "Unsupported native match title getter layout: {name}"
        ));
    }
    Ok(&code[start..code.len() - 1])
}

/// Resolve the local player's equipped catalog ID through the same table used
/// by LocalPlayerView. PlayerInfo.PrimaryTitle is not a reliable equipped ID.
fn local_selected_title(
    abc: &Abc,
    api: &Class,
    code: &mut Vec<u8>,
    local_player: &[u8],
    field: &str,
    rules: &[TitleOverride],
    lower: usize,
    constants: &mut Constants<'_>,
) -> Result<()> {
    let Some(table) = abc.classes.iter().find(|class| {
        abc.name(class.name)
            .is_ok_and(|name| name.full == "tagame.api:PlayerTitlesPlayerTitles")
    }) else {
        return Err("Missing equipped title table".into());
    };
    let checked =
        |class: &Class, name: &str, kind: u8, params: &[&str], returns: &str| -> Result<usize> {
            let entry = class
                .statics
                .iter()
                .find(|entry| {
                    entry.kind == kind
                        && abc.name(entry.name).is_ok_and(|value| value.local == name)
                })
                .ok_or_else(|| format!("Missing equipped title method {name}"))?;
            let method = entry
                .method
                .and_then(|id| abc.methods.get(id))
                .ok_or("Missing equipped title signature")?;
            if method.params.len() != params.len()
                || abc.name(method.returns)?.full != returns
                || method.params.iter().zip(params).any(|(index, expected)| {
                    !abc.name(*index).is_ok_and(|name| name.full == *expected)
                })
            {
                return Err(format!("Unsupported equipped title signature: {name}"));
            }
            Ok(entry.name)
        };
    let selected = checked(api, "SelectedTitle", 2, &[], ":int")?;
    let count = checked(table, "getRowCount", 1, &[], ":int")?;
    let id = checked(table, "GetId", 1, &[":int"], ":String")?;
    let index = |code: &mut Vec<u8>| {
        op(code, 0x60, api.name);
        op(code, 0x66, selected);
    };
    let source = |code: &mut Vec<u8>| {
        op(code, 0x60, table.name);
        index(code);
        op(code, 0x46, id);
        put(code, 1);
    };
    code.extend_from_slice(local_player);
    let remote = branch(code, 0x12); // iffalse
    index(code);
    code.extend([0x24, 0]); // pushbyte 0
    let negative = branch(code, 0x15); // iflt
    index(code);
    op(code, 0x60, table.name);
    op(code, 0x46, count);
    put(code, 0);
    let outside = branch(code, 0x18); // ifge
    source(code);
    code.push(0x20);
    let null = branch(code, 0x13);
    for rule in rules.iter().filter(|rule| rule.target_id.is_some()) {
        source(code);
        op(code, 0x46, lower);
        put(code, 0);
        op(
            code,
            0x2c,
            constants.string(&rule.target_id.as_ref().unwrap().to_ascii_lowercase()),
        );
        let mismatch = branch(code, 0x14);
        literal(code, field, rule, constants);
        code.push(0x48);
        let end = code.len();
        bind(code, mismatch, end)?;
    }
    let end = code.len();
    for at in [remote, negative, outside, null] {
        bind(code, at, end)?;
    }
    Ok(())
}

/// A call with no arguments and no result, run at the end of a method.
#[derive(Clone, Copy)]
pub enum Call<'a> {
    /// `this.name()`
    This(&'a str),
    /// `Class.name()` on a static method of another class, given as `package:Class`.
    Static { class: &'a str, name: &'a str },
}

const RETURN_VOID: u8 = 0x47;
const GET_LOCAL_0: u8 = 0xd0;
const GET_LEX: u8 = 0x60;
const CALL_PROP_VOID: u8 = 0x4f;

/// Insert `calls` just before the final `returnvoid` of `class.method` (an
/// instance method; `class` is `package:Class`). Every name used is already in
/// the ABC, so no constant pool changes: a method's own trait name is a
/// multiname that calls it. Branches stay valid because they are relative and
/// the insert point is the last instruction. Returns None when the movie has
/// no such class.
pub fn append_calls(
    data: &[u8],
    class: &str,
    method: &str,
    calls: &[Call<'_>],
) -> Result<Option<(Vec<u8>, usize)>> {
    let abc = Abc::parse(data)?;
    let Some(owner) = abc
        .classes
        .iter()
        .find(|c| abc.name(c.name).is_ok_and(|n| n.full == class))
    else {
        return Ok(None);
    };
    let trait_method = |traits: &[Trait], name: &str| {
        traits
            .iter()
            .find(|t| (1..=3).contains(&t.kind) && abc.name(t.name).is_ok_and(|n| n.local == name))
            .copied_name_and_method()
    };
    let (_, id) = trait_method(&owner.fields, method)
        .ok_or_else(|| format!("{class} has no method {method}"))?;
    let body = abc
        .bodies
        .iter()
        .find(|b| b.id == id)
        .ok_or("Method has no body")?;
    if body.exceptions != 0 {
        return Err(format!("{class}.{method} has exception handlers"));
    }
    let code = &data[body.code.clone()];
    if code.last() != Some(&RETURN_VOID) {
        return Err(format!("{class}.{method} does not end in returnvoid"));
    }
    let mut inserted = Vec::new();
    for call in calls {
        match *call {
            Call::This(name) => {
                let (multiname, _) = trait_method(&owner.fields, name)
                    .ok_or_else(|| format!("{class} has no method {name}"))?;
                inserted.push(GET_LOCAL_0);
                op(&mut inserted, CALL_PROP_VOID, multiname);
                put(&mut inserted, 0);
            }
            Call::Static {
                class: target,
                name,
            } => {
                let target = abc
                    .classes
                    .iter()
                    .find(|c| abc.name(c.name).is_ok_and(|n| n.full == target))
                    .ok_or_else(|| format!("Missing class {target}"))?;
                let (multiname, _) = trait_method(&target.statics, name)
                    .ok_or_else(|| format!("Missing static method {name}"))?;
                op(&mut inserted, GET_LEX, target.name);
                op(&mut inserted, CALL_PROP_VOID, multiname);
                put(&mut inserted, 0);
            }
        }
    }
    if code.ends_with(&[&inserted[..], &[RETURN_VOID]].concat()) {
        return Err(format!("{class}.{method} already has these calls"));
    }
    let mut new_code = code[..code.len() - 1].to_vec();
    new_code.extend(&inserted);
    new_code.push(RETURN_VOID);
    Ok(Some((replace_body_code(data, body, &new_code), 1)))
}

/// The embedded Workshop movie supplies this method. Leaving it as a
/// no-op keeps the Workshop and LAN controls available without a downloader.
/// Return the offset of the Instant Suite method's first instruction after
/// its scope setup. Leaving the method in place preserves all ABC indexes.
pub fn instant_suite_hook(data: &[u8]) -> Result<Option<(usize, bool)>> {
    if !data.windows(6).any(|bytes| bytes == b"hbxAsk") {
        return Ok(None);
    }
    let abc = Abc::parse(data)?;
    let Some(class) = abc.classes.iter().find(|class| {
        abc.name(class.name).is_ok_and(|name| name.local == "WinnerPrompt")
    }) else {
        return Ok(None);
    };
    let Some(method) = class.fields.iter().find_map(|field| {
        (abc.name(field.name).ok()?.local == "hbxAsk").then_some(field.method).flatten()
    }) else {
        return Ok(None);
    };
    let body = abc.bodies.iter().find(|body| body.id == method)
        .ok_or("Instant Suite method has no body")?;
    match data[body.code.clone()].get(..4) {
        Some([0xd0, 0x30, 0xd0, 0x66]) => Ok(Some((body.code.start + 2, true))),
        Some([0xd0, 0x30, RETURN_VOID, 0x66]) => Ok(Some((body.code.start + 2, false))),
        _ => Err("Instant Suite method layout changed".into()),
    }
}

pub const INSTANT_SUITE_ACTION: &str = "GetSCT";

pub fn has_instant_suite_bridge(data: &[u8]) -> bool {
    data.windows(b"HEBNIX_INSTANT_SUITE_BRIDGE".len()).any(|bytes| bytes == b"HEBNIX_INSTANT_SUITE_BRIDGE")
}

/// Replace the retired image request with a bounded poll of the native Shell bridge.
pub fn instant_suite_bridge(data: &[u8], enabled: bool) -> Result<Option<(Vec<u8>, usize)>> {
    let Some((offset, was_enabled)) = instant_suite_hook(data)? else {
        return Ok(None);
    };
    // Rewriting hbxGot a second time fails, so an installed bridge only needs its hook state synced.
    if has_instant_suite_bridge(data) {
        if was_enabled == enabled {
            return Ok(None);
        }
        let mut bytes = data.to_vec();
        bytes[offset] = if enabled { 0xd0 } else { RETURN_VOID };
        return Ok(Some((bytes, 1)));
    }
    let abc = Abc::parse(data)?;
    let class = abc.classes.iter().find(|class| {
        abc.name(class.name).is_ok_and(|name| name.full == "prompts:WinnerPrompt")
    }).ok_or("Winner prompt class is missing")?;
    let method = |name: &str| {
        let id = class.fields.iter().find_map(|field| {
            (abc.name(field.name).ok()?.local == name).then_some(field.method).flatten()
        }).ok_or_else(|| format!("Missing winner method {name}"))?;
        abc.bodies.iter().find(|body| body.id == id && body.exceptions == 0)
            .ok_or_else(|| format!("Missing winner method body {name}"))
    };
    let name = |full: &str| {
        abc.names.iter().position(|name| name.full == full)
            .ok_or_else(|| format!("Missing winner property {full}"))
    };
    let hooks = name("projectx.proxy:UIShellHooks")?;
    let native = name(":SHELL_CallUnrealFunction")?;
    let listener = name(":hbxNone")?;
    let deadline = name(":hbxL")?;
    let done = name(":hbxDone")?;
    let date = name(":Date")?;
    let time = name(":time")?;
    let add = name(":addEventListener")?;
    let remove = name(":removeEventListener")?;
    let got = name(":hbxGot")?;
    let mut strings = abc.strings.values.clone();
    let mut uints = Vec::new();
    let mut constants = Constants { strings: &mut strings, uints: &mut uints };
    let frame = constants.string("enterFrame");
    let shell_class = constants.string("GFxShell_TA");
    let shell = constants.string("Shell");
    let get_key = constants.string("GetKeyForAction");
    let action = constants.string(INSTANT_SUITE_ACTION);
    constants.string("HEBNIX_INSTANT_SUITE_BRIDGE");
    let clock = |code: &mut Vec<u8>| {
        op(code, 0x5d, date); // findpropstrict Date
        op(code, 0x4a, date); // constructprop Date()
        put(code, 0);
        op(code, 0x66, time);
    };
    let event_listener = |code: &mut Vec<u8>, operation| {
        code.push(0xd0);
        op(code, 0x2c, frame);
        code.push(0xd0);
        op(code, 0x66, listener);
        op(code, 0x4f, operation);
        put(code, 2);
    };
    let mut ask = vec![0xd0, 0x30, if enabled { 0xd0 } else { RETURN_VOID }];
    op(&mut ask, 0x66, done);
    let start = branch(&mut ask, 0x12); // iffalse
    ask.push(RETURN_VOID);
    let at = ask.len();
    bind(&mut ask, start, at)?;
    ask.extend([0xd0, 0x26]); // this, true
    op(&mut ask, 0x61, done);
    ask.push(0xd0);
    clock(&mut ask);
    op(&mut ask, 0x25, 5_000); // pushshort
    ask.push(0xa0); // add
    op(&mut ask, 0x61, deadline);
    event_listener(&mut ask, add);
    ask.extend([0xd0, 0x20]); // this, null
    op(&mut ask, 0x4f, listener);
    ask.extend([1, RETURN_VOID]);

    // The native function returns decimal epoch milliseconds followed by one
    // action digit. Expired or empty replies keep polling until the deadline.
    let mut poll = vec![0xd0, 0x30];
    clock(&mut poll);
    poll.extend([0x75, 0xd5, 0xd1, 0xd0]); // convert_d; now = local1
    op(&mut poll, 0x66, deadline);
    let expired = branch(&mut poll, 0x18); // ifge
    op(&mut poll, 0x60, hooks);
    op(&mut poll, 0x66, native);
    let unavailable = branch(&mut poll, 0x12);
    op(&mut poll, 0x60, hooks);
    op(&mut poll, 0x2c, shell_class);
    op(&mut poll, 0x2c, shell);
    poll.extend([0x24, 0]);
    op(&mut poll, 0x2c, get_key);
    op(&mut poll, 0x2c, action);
    poll.push(0x27); // false
    op(&mut poll, 0x46, native);
    poll.extend([6, 0x75, 0xd6, 0xd2, 0xd1, 0x24, 10, 0xa2]); // reply, now * 10
    let fresh = branch(&mut poll, 0x17); // ifgt
    let at = poll.len();
    bind(&mut poll, unavailable, at)?;
    poll.push(RETURN_VOID);
    let at = poll.len();
    bind(&mut poll, fresh, at)?;
    event_listener(&mut poll, remove);
    poll.extend([0xd0, 0xd2, 0x24, 10, 0xa4, 0x73]); // this, int(reply % 10)
    op(&mut poll, 0x4f, got);
    poll.extend([1, RETURN_VOID]);
    let at = poll.len();
    bind(&mut poll, expired, at)?;
    event_listener(&mut poll, remove);
    poll.push(RETURN_VOID);

    let got_body = method("hbxGot")?;
    let old = &data[got_body.code.clone()];
    // Retain the original action dispatch, replacing event.target.width
    // with the command digit passed by the poller.
    let mut dispatch = vec![0xd0, 0x30, 0xd1, 0x73, 0xd6];
    let mut reader = Reader { data: old, at: 3 };
    if reader.byte()? != 0x66 || abc.name(reader.index()?)?.local != "target"
        || reader.byte()? != 0x66 || abc.name(reader.index()?)?.local != "width"
        || reader.take(2)? != [0x73, 0xd6]
    {
        return Err("Unexpected Instant Suite action dispatch".into());
    }
    dispatch.extend_from_slice(&old[reader.at..]);

    let removed = method("handleRemovedFromStage")?;
    let old = &data[removed.code.clone()];
    if old.last() != Some(&RETURN_VOID) {
        return Err("Unexpected winner prompt removal handler".into());
    }
    let mut cleanup = old[..old.len() - 1].to_vec();
    event_listener(&mut cleanup, remove);
    cleanup.extend([0xd0, 0x27]); // this, false
    op(&mut cleanup, 0x61, done);
    cleanup.push(RETURN_VOID);
    let mut edits = Vec::new();
    for (body, code, locals) in [
        (method("hbxAsk")?, ask, 2),
        (method("hbxNone")?, poll, 3),
        (got_body, dispatch, 3),
        (removed, cleanup, removed.locals),
    ] {
        let mut replacement = Vec::new();
        for value in [body.id, body.stack.max(8), locals, body.init_scope, body.max_scope, code.len()] {
            put(&mut replacement, value);
        }
        replacement.extend(code);
        replacement.extend_from_slice(&data[body.code.end..body.span.end]);
        edits.push((body.span.clone(), replacement));
    }
    let mut pool = Vec::new();
    put(&mut pool, strings.len());
    pool.extend_from_slice(&data[abc.strings.entries..abc.strings.span.end]);
    for value in &strings[abc.strings.count..] {
        put(&mut pool, value.len());
        pool.extend(value.as_bytes());
    }
    edits.push((abc.strings.span, pool));
    edits.sort_by_key(|(range, _)| range.start);
    let mut output = data.to_vec();
    for (range, bytes) in edits.into_iter().rev() {
        output.splice(range, bytes);
    }
    if instant_suite_hook(&output)?.map(|(_, on)| on) != Some(enabled) {
        return Err("Instant Suite bridge validation failed".into());
    }
    Ok(Some((output, 1)))
}

pub fn live_chat_paste(data: &[u8]) -> Result<Option<(Vec<u8>, usize)>> {
    let abc = Abc::parse(data)?;
    let Some(class) = abc.classes.iter().find(|c| abc.name(c.name).is_ok_and(|n| n.local == "HudScreen")) else { return Ok(None); };
    let Some(id) = class.fields.iter().find_map(|f| (abc.name(f.name).ok()?.local == "hbxPaste").then_some(f.method).flatten()) else { return Ok(None); };
    if abc.strings.values.iter().any(|s| s == "HEBNIX_LIVE_CHAT_PASTE") { return Ok(None); }
    let body = abc.bodies.iter().find(|b| b.id == id && b.exceptions == 0).ok_or("Unsupported chat paste method body")?;
    let old = &data[body.code.clone()];
    if !old.starts_with(&[0xd0, 0x30]) { return Err("Chat paste scope prologue changed".into()); }
    let find = |name: &str| abc.names.iter().position(|n| n.full == name).ok_or_else(|| format!("Chat paste is missing {name}"));
    let hooks = find("projectx.proxy:UIShellHooks")?;
    let native = find(":SHELL_CallUnrealFunction")?;
    let mut strings = abc.strings.values.clone();
    let mut uints = Vec::new();
    let mut constants = Constants { strings: &mut strings, uints: &mut uints };
    let mut code = vec![0xd0, 0x30];
    op(&mut code, 0x60, hooks);
    for value in ["GFxShell_TA", "Shell"] { op(&mut code, 0x2c, constants.string(value)); }
    code.extend([0x24, 0]);
    for value in ["GetKeyForAction", "HbxLive.mods.chat-paste"] { op(&mut code, 0x2c, constants.string(value)); }
    code.push(0x27);
    op(&mut code, 0x46, native); put(&mut code, 6);
    code.push(0x70);
    op(&mut code, 0x2c, constants.string("1"));
    let allowed = branch(&mut code, 0x19);
    code.push(RETURN_VOID);
    let resume = code.len(); bind(&mut code, allowed, resume)?;
    code.extend_from_slice(&old[2..]);
    constants.string("HEBNIX_LIVE_CHAT_PASTE");
    let mut replacement = Vec::new();
    for value in [body.id, body.stack.max(8), body.locals, body.init_scope, body.max_scope, code.len()] { put(&mut replacement, value); }
    replacement.extend(code);
    replacement.extend_from_slice(&data[body.code.end..body.span.end]);
    let mut pool = Vec::new(); put(&mut pool, strings.len());
    pool.extend_from_slice(&data[abc.strings.entries..abc.strings.span.end]);
    for value in &strings[abc.strings.count..] { put(&mut pool, value.len()); pool.extend(value.as_bytes()); }
    let mut edits = vec![(body.span.clone(), replacement), (abc.strings.span.clone(), pool)];
    edits.sort_by_key(|(span, _)| span.start);
    let mut out = data.to_vec();
    for (span, bytes) in edits.into_iter().rev() { out.splice(span, bytes); }
    Abc::parse(&out)?;
    Ok(Some((out, 1)))
}
pub fn has_chat_paste(data: &[u8]) -> Result<bool> {
    let abc = Abc::parse(data)?;
    Ok(abc.classes.iter().any(|c| abc.name(c.name).is_ok_and(|n| n.local == "HudScreen")
        && c.fields.iter().any(|f| abc.name(f.name).is_ok_and(|n| n.local == "hbxPaste"))))
}

/// Start the independent boost helper from the nested HUD's own constructor.
/// Only an append-only string and the constructor tail belong to this hook.
pub fn live_boost(data: &[u8], enable: bool) -> Result<Option<(Vec<u8>, usize)>> {
    let abc = Abc::parse(data)?;
    let Some(class) = abc.classes.iter().find(|c| abc.name(c.name).is_ok_and(|n| n.local == "HudScreen")) else { return Ok(None); };
    let body = abc.bodies.iter().find(|b| b.id == class.init && b.exceptions == 0)
        .ok_or("Unsupported boost HUD constructor")?;
    let old = &data[body.code.clone()];
    if old.last() != Some(&RETURN_VOID) { return Err("Boost HUD constructor ending changed".into()); }
    let find = |name: &str| abc.names.iter().position(|n| n.full == name)
        .ok_or_else(|| format!("Boost HUD is missing {name}"));
    let utility = find("projectx.utils:ClassUtils")?;
    let lookup = find(":getClassDefinition")?;
    let mut strings = abc.strings.values.clone();
    let existed = strings.iter().position(|s| s == "HbxBoostMeter");
    if !enable && existed.is_none() { return Ok(None); }
    let index = existed.unwrap_or_else(|| { strings.push("HbxBoostMeter".into()); strings.len() - 1 });
    let mut hook = Vec::new();
    op(&mut hook, 0x60, utility);
    hook.push(0xd0);
    op(&mut hook, 0x2c, index);
    op(&mut hook, 0x46, lookup); put(&mut hook, 2);
    hook.push(0x2a); // dup Class; retain a value for either branch
    let absent = branch(&mut hook, 0x12);
    hook.push(0xd0);
    op(&mut hook, 0x42, 1); // new helper(this)
    hook.push(0x29);
    let done = branch(&mut hook, 0x10);
    let missing = hook.len(); bind(&mut hook, absent, missing)?;
    hook.push(0x29);
    let end = hook.len(); bind(&mut hook, done, end)?;
    let installed = old[..old.len() - 1].ends_with(&hook);
    if installed == enable { return Ok(None); }
    let mut code = if enable { old[..old.len() - 1].to_vec() }
        else { old[..old.len() - 1 - hook.len()].to_vec() };
    if enable { code.extend(&hook); }
    code.push(RETURN_VOID);
    let mut replacement = Vec::new();
    for value in [body.id, body.stack.max(3), body.locals, body.init_scope, body.max_scope, code.len()] { put(&mut replacement, value); }
    replacement.extend(code);
    replacement.extend_from_slice(&data[body.code.end..body.span.end]);
    // An unused trailing constant can be removed exactly. If another feature
    // appended constants later, keep indexes stable and leave this inert string.
    if !enable && index + 1 == strings.len() { strings.pop(); }
    let mut pool = Vec::new(); put(&mut pool, strings.len());
    for value in strings.iter().skip(1) { put(&mut pool, value.len()); pool.extend(value.as_bytes()); }
    let mut edits = vec![(body.span.clone(), replacement), (abc.strings.span.clone(), pool)];
    edits.sort_by_key(|(span, _)| span.start);
    let mut out = data.to_vec();
    for (span, bytes) in edits.into_iter().rev() { out.splice(span, bytes); }
    Abc::parse(&out)?;
    Ok(Some((out, 1)))
}

fn replace_body_code(data: &[u8], body: &Body, new_code: &[u8]) -> Vec<u8> {
    let mut rebuilt = Vec::new();
    put(&mut rebuilt, body.id);
    // Each call leaves at most a class and a receiver on the operand stack.
    put(&mut rebuilt, body.stack.max(2));
    put(&mut rebuilt, body.locals);
    put(&mut rebuilt, body.init_scope);
    put(&mut rebuilt, body.max_scope);
    put(&mut rebuilt, new_code.len());
    rebuilt.extend(new_code);
    rebuilt.extend(&data[body.code.end..body.span.end]);
    let mut out = data[..body.span.start].to_vec();
    out.extend(rebuilt);
    out.extend(&data[body.span.end..]);
    out
}

struct Instruction {
    at: usize,
    opcode: u8,
    /// First index operand (a multiname for property and class opcodes).
    index: usize,
    /// Where a branch lands.
    target: Option<usize>,
}

fn instructions(code: &[u8]) -> Result<Vec<Instruction>> {
    let mut r = Reader { data: code, at: 0 };
    let mut out = Vec::new();
    while r.at < code.len() {
        let at = r.at;
        let opcode = r.byte()?;
        let (mut index, mut target) = (0, None);
        match opcode {
            0x0c..=0x1a => {
                let s = r.take(3)?;
                let relative = i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8;
                target = Some(
                    r.at.checked_add_signed(relative as isize)
                        .filter(|to| *to < code.len())
                        .ok_or("Invalid method branch")?,
                );
            }
            0x24 | 0x65 => {
                r.byte()?;
            }
            0x04..=0x06 | 0x08 | 0x25 | 0x2c..=0x2f | 0x31 | 0x40..=0x42 | 0x49 | 0x53
            | 0x55 | 0x56 | 0x58..=0x5a | 0x5d | 0x5e | 0x60..=0x63 | 0x66 | 0x68 | 0x6a
            | 0x6c..=0x6f | 0x80 | 0x86 | 0x92 | 0x94 | 0xb2 | 0xc2 | 0xc3 => {
                index = r.index()?;
            }
            0x32 | 0x43..=0x46 | 0x4a | 0x4c | 0x4e | 0x4f => {
                index = r.index()?;
                r.index()?;
            }
            0x01..=0x03 | 0x07 | 0x09 | 0x1c..=0x21 | 0x23 | 0x26..=0x2b | 0x30 | 0x47 | 0x48
            | 0x57 | 0x64 | 0x70..=0x78 | 0x81 | 0x82 | 0x85 | 0x87 | 0x90 | 0x91 | 0x93
            | 0x95..=0x97 | 0xa0..=0xb1 | 0xb3 | 0xb4 | 0xc0 | 0xc1 | 0xc4..=0xc7
            | 0xd0..=0xd7 => {}
            _ => return Err(format!("Unsupported method instruction 0x{opcode:02x}")),
        }
        out.push(Instruction { at, opcode, index, target });
    }
    Ok(out)
}

/// The team-coloured branch of `onTeamColorChanged` ends by jumping over the
/// normal branch to the final return. Returns that jump and that return.
fn colour_branch_ends(abc: &Abc, list: &[Instruction]) -> Option<(usize, usize)> {
    let read = list.windows(2).position(|pair| {
        pair[0].opcode == 0x66
            && abc.name(pair[0].index).is_ok_and(|name| name.local == "m_bTeamColored")
            && pair[1].opcode == 0x12
    })?;
    let normal = list[read + 1].target?;
    let jump = &list[list.iter().position(|i| i.at == normal)?.checked_sub(1)?];
    let last = list.last()?;
    (last.opcode == RETURN_VOID && jump.opcode == 0x10 && jump.target == Some(last.at))
        .then_some((jump.at, last.at))
}

/// Inserts `team` ahead of the team branch's closing jump and `normal` ahead of
/// the final return, moving every branch to match.
fn add_ring_colours(abc: &Abc, code: &[u8], team: &[u8], normal: &[u8]) -> Result<Vec<u8>> {
    let list = instructions(code)?;
    let (jump, last) = colour_branch_ends(abc, &list)
        .ok_or("This Rocket League build has an unsupported boost HUD colour handler")?;
    let mut out = code[..jump].to_vec();
    out.extend(team);
    out.extend(&code[jump..last]);
    out.extend(normal);
    out.extend(&code[last..]);
    for i in &list {
        let Some(to) = i.target else { continue };
        let from = i.at + if i.at >= jump { team.len() } else { 0 }
            + if i.at >= last { normal.len() } else { 0 };
        // A branch onto an insertion point runs the new code first, except the
        // team branch's jump, which must still skip the normal colours.
        let moved = to
            + if to > jump { team.len() } else { 0 }
            + if to == last && i.at == jump { normal.len() } else { 0 };
        bind(&mut out, from + 1, moved)?;
    }
    Ok(out)
}

/// Undoes `add_ring_colours`, or None when the code isn't its exact output.
fn remove_ring_colours(abc: &Abc, code: &[u8], team: &[u8], normal: &[u8]) -> Result<Option<Vec<u8>>> {
    let list = instructions(code)?;
    let Some((jump, last)) = colour_branch_ends(abc, &list) else {
        return Ok(None);
    };
    let (Some(team_at), Some(normal_at)) = (jump.checked_sub(team.len()), last.checked_sub(normal.len())) else {
        return Ok(None);
    };
    if &code[team_at..jump] != team || &code[normal_at..last] != normal || normal_at < jump {
        return Ok(None);
    }
    let shift = |x: usize| {
        x - x.saturating_sub(team_at).min(team.len()) - x.saturating_sub(normal_at).min(normal.len())
    };
    let mut out = code[..team_at].to_vec();
    out.extend(&code[jump..normal_at]);
    out.extend(&code[last..]);
    for i in &list {
        let inserted = (team_at..jump).contains(&i.at) || (normal_at..last).contains(&i.at);
        if let (false, Some(to)) = (inserted, i.target) {
            bind(&mut out, shift(i.at) + 1, shift(to))?;
        }
    }
    Ok((add_ring_colours(abc, &out, team, normal)? == code).then_some(out))
}

/// A `BoostMeterView` method and the name index of `fillProgressBar`, or None
/// for an ABC without that class.
fn boost_method<'a>(abc: &'a Abc, name: &str) -> Result<Option<(&'a Body, usize)>> {
    let Some(owner) = abc.classes.iter().find(|class| {
        abc.name(class.name)
            .is_ok_and(|name| name.full == "tagame.hud:BoostMeterView")
    }) else {
        return Ok(None);
    };
    let field = |name: &str| {
        owner
            .fields
            .iter()
            .find(|field| abc.name(field.name).is_ok_and(|entry| entry.local == name))
            .ok_or_else(|| format!("Boost HUD is missing {name}"))
    };
    let method = field(name)?
        .method
        .ok_or_else(|| format!("Missing boost HUD method {name}"))?;
    let body = abc
        .bodies
        .iter()
        .find(|body| body.id == method)
        .ok_or_else(|| format!("Missing boost HUD method body {name}"))?;
    if body.exceptions != 0 {
        return Err(format!("This Rocket League build has an unsupported boost HUD {name}"));
    }
    Ok(Some((body, field("fillProgressBar")?.name)))
}

/// Keeps the team colour after a boost pickup: the game tweens `fillProgressBar`
/// back to `COLOR_NORMAL`, so it gets the same team-or-normal choice the game
/// makes for `fillProgressBarTinted`. None when there is nothing to change.
fn patch_pickup_tween(data: &[u8], enable: bool) -> Result<Option<Vec<u8>>> {
    const UNSUPPORTED: &str = "This Rocket League build has an unsupported boost pickup animation";
    let abc = Abc::parse(data)?;
    let Some((body, fill)) = boost_method(&abc, "onBoostChanged")? else {
        return Ok(None);
    };
    let code = &data[body.code.clone()];
    let list = instructions(code)?;
    let named = |i: &Instruction, opcode: u8, local: &str| {
        i.opcode == opcode && abc.name(i.index).is_ok_and(|name| name.local == local)
    };
    // to(this.fillProgressBar, duration, {colorTransform: <value>, ...})
    let value = list
        .windows(4)
        .find(|w| {
            w[0].opcode == 0x66
                && w[0].index == fill
                && w[1].opcode == 0x2f
                && w[2].opcode == 0x2c
        })
        .map(|w| w[3].at)
        .ok_or(UNSUPPORTED)?;
    let operand = |opcode: u8, local: &str| {
        list.iter()
            .find(|i| named(i, opcode, local))
            .map(|i| i.index)
            .ok_or(UNSUPPORTED)
    };
    let normal_colour = operand(GET_LEX, "COLOR_NORMAL")?;
    let mut plain = Vec::new();
    op(&mut plain, GET_LEX, normal_colour);
    let mut team = vec![GET_LOCAL_0];
    op(&mut team, 0x66, operand(0x66, "m_bTeamColored")?);
    let skip_team = branch(&mut team, 0x12);
    team.push(GET_LOCAL_0);
    op(&mut team, 0x66, operand(0x66, "m_teamStyle")?);
    op(&mut team, 0x66, operand(0x66, "colorTransform")?);
    team.push(0x82); // coerce_a
    let skip_normal = branch(&mut team, 0x10);
    let normal = team.len();
    team.extend(&plain);
    team.push(0x82);
    let end = team.len();
    bind(&mut team, skip_team, normal)?;
    bind(&mut team, skip_normal, end)?;

    let (from, to) = if code[value..].starts_with(&team) {
        if enable {
            return Ok(None);
        }
        (&team, &plain)
    } else if code[value..].starts_with(&plain) {
        if !enable {
            return Ok(None);
        }
        (&plain, &team)
    } else {
        return Err("The boost pickup animation was modified by another patch".into());
    };
    let old_end = value + from.len();
    let shift = |x: usize| if x >= old_end { x - from.len() + to.len() } else { x };
    let mut out = code[..value].to_vec();
    out.extend(to);
    out.extend(&code[old_end..]);
    for i in &list {
        // Branches inside the replaced value go with it.
        if let (false, Some(target)) = ((value..old_end).contains(&i.at), i.target) {
            bind(&mut out, shift(i.at) + 1, shift(target))?;
        }
    }
    Ok(Some(replace_body_code(data, body, &out)))
}

/// Extend the team's existing colour transform to the visible boost fill, both
/// when the team colour changes and after a boost pickup.
pub fn patch_boost_ring(
    data: &[u8],
    enable: bool,
) -> Result<Option<(Vec<u8>, usize)>> {
    let handler = patch_colour_handler(data, enable)?;
    let tween = patch_pickup_tween(handler.as_deref().unwrap_or(data), enable)?;
    let methods = usize::from(handler.is_some()) + usize::from(tween.is_some());
    Ok(tween.or(handler).map(|data| (data, methods)))
}

/// Patch state comes from the handler's own instructions: the game never
/// colours `fillProgressBar` there, so a handler that does has been patched.
fn patch_colour_handler(data: &[u8], enable: bool) -> Result<Option<Vec<u8>>> {
    let abc = Abc::parse(data)?;
    let Some((body, fill)) = boost_method(&abc, "onTeamColorChanged")? else {
        return Ok(None);
    };
    let code = &data[body.code.clone()];
    let list = instructions(code)?;
    // The operands come from the handler itself: name indices move between builds.
    let operand = |opcode: u8, local: &str| {
        list.iter()
            .find(|i| i.opcode == opcode && abc.name(i.index).is_ok_and(|name| name.local == local))
            .map(|i| i.index)
            .ok_or_else(|| format!("Boost HUD colour handler no longer uses {local}"))
    };
    let transform = operand(0x66, "transform")?;
    let set_colour = operand(0x61, "colorTransform")?;
    let colour_class = operand(0x80, "ColorTransform")?;
    let mut receiver = vec![GET_LOCAL_0];
    op(&mut receiver, 0x66, fill);
    op(&mut receiver, 0x66, transform);
    // this.fillProgressBar.transform.colorTransform = this.m_teamStyle.colorTransform
    let mut team = receiver.clone();
    team.push(GET_LOCAL_0);
    op(&mut team, 0x66, operand(0x66, "m_teamStyle")?);
    op(&mut team, 0x66, operand(0x66, "colorTransform")?);
    op(&mut team, 0x61, set_colour);
    // new ColorTransform() restores the original texture colours.
    let mut normal = receiver;
    op(&mut normal, 0x5d, colour_class);
    op(&mut normal, 0x4a, colour_class);
    normal.push(0);
    op(&mut normal, 0x61, set_colour);

    let patched = list.iter().any(|i| i.opcode == 0x66 && i.index == fill);
    let replacement = match (patched, enable) {
        (true, _) => {
            let original = remove_ring_colours(&abc, code, &team, &normal)?
                .ok_or("The team-coloured boost ring was modified by another patch")?;
            if enable {
                return Ok(None);
            }
            original
        }
        (false, true) => add_ring_colours(&abc, code, &team, &normal)?,
        (false, false) => return Ok(None),
    };
    Ok(Some(replace_body_code(data, body, &replacement)))
}

trait NameAndMethod {
    fn copied_name_and_method(self) -> Option<(usize, usize)>;
}
impl NameAndMethod for Option<&Trait> {
    fn copied_name_and_method(self) -> Option<(usize, usize)> {
        self.and_then(|t| t.method.map(|m| (t.name, m)))
    }
}

/// Returns None for ABCs without the game's title API. Existing indices remain
/// valid: only new pool entries and complete, validated method bodies are added.
pub(super) fn patch(data: &[u8], rules: &[TitleOverride]) -> Result<Option<(Vec<u8>, usize)>> {
    let abc = Abc::parse(data)?;
    let Some(api) = abc.classes.iter().find(|class| {
        abc.name(class.name)
            .is_ok_and(|name| name.full == "tagame.api:PlayerTitles")
    }) else {
        return Ok(None);
    };
    if abc.strings.values.iter().any(|value| value == MARKER) {
        return Err("Title movie already patched without a matching restore baseline".into());
    }
    let data_class = abc
        .classes
        .iter()
        .find(|class| {
            abc.name(class.name)
                .is_ok_and(|name| name.full == "tagame.api:PlayerTitleData")
        })
        .ok_or("Missing PlayerTitleData class")?;
    if !abc
        .methods
        .get(data_class.init)
        .ok_or("Invalid title constructor")?
        .params
        .is_empty()
    {
        return Err("Unsupported title constructor".into());
    }
    let mut fields = HashMap::new();
    for field in &data_class.fields {
        if field.kind == 0 {
            fields.insert(abc.name(field.name)?.local.as_str(), field.name);
        }
    }
    for field in ["Id", "Text", "Color", "GlowColor"] {
        if !fields.contains_key(field) {
            return Err(format!("Missing title field {field}"));
        }
    }
    let lower = abc
        .names
        .iter()
        .position(|name| name.local == "toLowerCase")
        .ok_or("Missing String.toLowerCase name")?;
    let central = api
        .statics
        .iter()
        .find(|entry| {
            abc.name(entry.name)
                .is_ok_and(|name| name.local == "GetTitleData")
        })
        .and_then(|entry| entry.method)
        .ok_or("Missing static title getter")?;
    let method = abc.methods.get(central).ok_or("Invalid title method")?;
    if method.params.len() != 1
        || abc.name(method.params[0])?.full != ":String"
        || abc.name(method.returns)?.full != "tagame.api:PlayerTitleData"
    {
        return Err("Unsupported title getter signature".into());
    }
    let mut strings = abc.strings.values.clone();
    let mut uints = abc.uints.values.clone();
    let mut constants = Constants {
        strings: &mut strings,
        uints: &mut uints,
    };
    constants.string(MARKER);
    let mut jobs = vec![(central, None)];
    for class in &abc.classes {
        let class_name = &abc.name(class.name)?.full;
        let source = match class_name.as_str() {
            "tagame.api:PlayerTitlesPlayerTitlesRow" => "Id",
            "tagame.api:PartyMemberProfileRow" => "Title",
            "tagame.api:PlayerInfoRow" => "PrimaryTitle",
            _ => continue,
        };
        let Some(source_name) = class
            .fields
            .iter()
            .find(|field| {
                field.kind == 2 && abc.name(field.name).is_ok_and(|name| name.local == source)
            })
            .map(|field| field.name)
        else {
            continue;
        };
        let source_method = class
            .fields
            .iter()
            .find(|field| field.name == source_name)
            .and_then(|field| field.method)
            .and_then(|index| abc.methods.get(index))
            .ok_or("Missing title ID getter signature")?;
        if !source_method.params.is_empty() || abc.name(source_method.returns)?.full != ":String" {
            return Err("Unsupported title ID getter type".into());
        }
        for field in &class.fields {
            let name = &abc.name(field.name)?.local;
            let wanted = match class_name.as_str() {
                "tagame.api:PlayerTitlesPlayerTitlesRow" => {
                    matches!(name.as_str(), "Text" | "Color" | "GlowColor")
                }
                "tagame.api:PartyMemberProfileRow" => {
                    matches!(name.as_str(), "TitleText" | "TitleColor" | "TitleGlowColor")
                }
                // Match banners and the scoreboard use the already resolved
                // XPTitle string rather than calling PlayerTitles.GetTitleData.
                // Keep PrimaryTitle as the original ID used to select a rule.
                _ => matches!(name.as_str(), "XPTitle" | "TitleColor" | "TitleGlowColor"),
            };
            if wanted && field.kind == 2 {
                jobs.push((
                    field.method.ok_or("Missing row getter")?,
                    Some((TitleIdSource::Property(source_name), name.clone())),
                ));
            }
        }
    }
    // Some HUD views use PlayerInfo.GetXPTitle(rowIndex) directly rather
    // than constructing a PlayerInfoRow. Cover that public API as well.
    if let Some(class) = abc.classes.iter().find(|class| {
        abc.name(class.name)
            .is_ok_and(|name| name.full == "tagame.api:PlayerInfo")
    }) {
        let source = class
            .statics
            .iter()
            .find(|entry| {
                abc.name(entry.name)
                    .is_ok_and(|name| name.local == "GetPrimaryTitle")
            })
            .ok_or("Missing indexed title ID getter")?;
        let method = source
            .method
            .and_then(|id| abc.methods.get(id))
            .ok_or("Missing indexed title ID signature")?;
        if method.params.len() != 1
            || abc.name(method.params[0])?.full != ":int"
            || abc.name(method.returns)?.full != ":String"
        {
            return Err("Unsupported indexed title ID getter".into());
        }
        for entry in &class.statics {
            let name = &abc.name(entry.name)?.local;
            if matches!(
                name.as_str(),
                "GetXPTitle" | "GetTitleColor" | "GetTitleGlowColor"
            ) {
                jobs.push((
                    entry.method.ok_or("Missing indexed title getter")?,
                    Some((
                        TitleIdSource::Indexed {
                            class: class.name,
                            getter: source.name,
                        },
                        name[3..].to_string(),
                    )),
                ));
            }
        }
    }
    let mut edits: Vec<(Range<usize>, Vec<u8>)> = Vec::new();
    for (id, row) in &jobs {
        let body = abc
            .bodies
            .iter()
            .find(|body| body.id == *id)
            .ok_or("Title getter has no body")?;
        let original = &data[body.code.clone()];
        let added_scope = row.as_ref().is_some_and(|(source, field)| {
            matches!(source, TitleIdSource::Property(name) if abc.name(*name).is_ok_and(|name| name.local == "PrimaryTitle"))
                && field == "XPTitle"
                && modified_xp_title(original)
        });
        let prologue = if added_scope { Ok(0) } else { prologue_len(original) }.map_err(|error| {
            let field = row.as_ref().map_or("GetTitleData", |(_, field)| field);
            format!(
                "{error} in {field} (method {id}, starts with {:02x?})",
                &original[..original.len().min(8)]
            )
        })?;
        if body.exceptions != 0 || (!added_scope && body.max_scope <= body.init_scope) {
            return Err(format!(
                "Unsupported title method framing: method {id}, exceptions {}, scope {}->{}, prefix {:02x?}",
                body.exceptions,
                body.init_scope,
                body.max_scope,
                &original[..original.len().min(8)]
            ));
        }
        if let Some((source, field)) = row {
            let method = abc
                .methods
                .get(*id)
                .ok_or("Missing title getter signature")?;
            let valid_params = match source {
                TitleIdSource::Property(_) => method.params.is_empty(),
                TitleIdSource::Indexed { .. } => {
                    method.params.len() == 1 && abc.name(method.params[0])?.full == ":int"
                }
            };
            let expected = if matches!(field.as_str(), "Text" | "TitleText" | "XPTitle") {
                ":String"
            } else {
                ":uint"
            };
            if !valid_params
                || abc.name(method.returns)?.full != expected
                || original.last() != Some(&0x48)
            {
                return Err("Unsupported title display getter".into());
            }
        }
        let mut code = original[..prologue].to_vec();
        if added_scope {
            code.extend([0xd0, 0x30]); // getlocal_0, pushscope
        }
        let source = |code: &mut Vec<u8>| {
            if let Some((source, _)) = row {
                match source {
                    TitleIdSource::Property(name) => {
                        code.push(0xd0);
                        op(code, 0x66, *name);
                    }
                    TitleIdSource::Indexed { class, getter } => {
                        op(code, 0x60, *class);
                        code.push(0xd1);
                        op(code, 0x46, *getter);
                        put(code, 1);
                    }
                }
            } else {
                code.push(0xd1);
            }
        };
        source(&mut code);
        code.push(0x20);
        let null = branch(&mut code, 0x13);
        source(&mut code);
        op(&mut code, 0x2c, constants.string(""));
        let empty = branch(&mut code, 0x13);
        // Specific overrides win over the optional legacy wildcard.
        for rule in rules
            .iter()
            .filter(|rule| rule.target_id.is_some())
            .chain(rules.iter().filter(|rule| rule.target_id.is_none()))
        {
            let mismatch = if let Some(target) = &rule.target_id {
                source(&mut code);
                op(&mut code, 0x46, lower);
                put(&mut code, 0);
                op(
                    &mut code,
                    0x2c,
                    constants.string(&target.to_ascii_lowercase()),
                );
                Some(branch(&mut code, 0x14))
            } else {
                None
            };
            if let Some((_, field)) = row {
                literal(&mut code, field, rule, &mut constants);
            } else {
                op(&mut code, 0x5d, data_class.name);
                op(&mut code, 0x4a, data_class.name);
                put(&mut code, 0);
                code.push(0x2a);
                source(&mut code);
                op(&mut code, 0x61, fields["Id"]);
                for field in ["Text", "Color", "GlowColor"] {
                    code.push(0x2a);
                    literal(&mut code, field, rule, &mut constants);
                    op(&mut code, 0x61, fields[field]);
                }
            }
            code.push(0x48);
            if let Some(at) = mismatch {
                let end = code.len();
                bind(&mut code, at, end)?;
            }
        }
        let fallback = code.len();
        bind(&mut code, null, fallback)?;
        bind(&mut code, empty, fallback)?;
        // Match data may leave PrimaryTitle empty (or use it for a different
        // title system) while XPTitle contains the equipped title's resolved text.
        // Read the original native values directly: calling patched XPTitle here
        // would recurse, and calling patched colours would contaminate matching.
        if let Some((source, field)) = row {
            if let Some(class) = abc.classes.iter().find(|class| {
                abc.name(class.name).is_ok_and(|name| match source {
                    TitleIdSource::Property(name_id) => {
                        name.full == "tagame.api:PlayerInfoRow"
                            && abc
                                .name(*name_id)
                                .is_ok_and(|name| name.local == "PrimaryTitle")
                    }
                    TitleIdSource::Indexed { class: name_id, .. } => {
                        class.name == *name_id && name.full == "tagame.api:PlayerInfo"
                    }
                })
            }) {
                let local_player = native_player_value(&abc, data, class, "bLocalPlayer", source)?;
                local_selected_title(
                    &abc,
                    api,
                    &mut code,
                    local_player,
                    field,
                    rules,
                    lower,
                    &mut constants,
                )?;
                // A modified getter can have branches and cannot be inlined as
                // a native expression. ID and local-player matching still apply.
                if !matches!(source, TitleIdSource::Property(_))
                    || !has_modified_row_xp_title(&abc, data, class)
                {
                    let text = native_player_value(&abc, data, class, "XPTitle", source)?;
                    let color = native_player_value(&abc, data, class, "TitleColor", source)?;
                    let glow = native_player_value(&abc, data, class, "TitleGlowColor", source)?;
                    for rule in rules.iter().filter(|rule| rule.target_id.is_some()) {
                        let Some(appearance) = &rule.original else {
                            continue;
                        };
                        if appearance.text.is_empty() {
                            continue;
                        }
                        code.extend_from_slice(text);
                        code.push(0x20);
                        let null = branch(&mut code, 0x13);
                        code.extend_from_slice(text);
                        op(&mut code, 0x46, lower);
                        put(&mut code, 0);
                        op(
                            &mut code,
                            0x2c,
                            constants.string(&appearance.text.to_ascii_lowercase()),
                        );
                        let mismatch = branch(&mut code, 0x14);
                        let color_mismatch = appearance.color.map(|value| {
                            code.extend_from_slice(color);
                            op(&mut code, 0x2e, constants.uint(0xffffff));
                            code.push(0xa8); // bitand: ignore native ARGB alpha
                            op(&mut code, 0x2e, constants.uint(value));
                            branch(&mut code, 0x14)
                        });
                        code.extend_from_slice(glow);
                        op(&mut code, 0x2e, constants.uint(0xffffff));
                        code.push(0xa8);
                        op(&mut code, 0x2e, constants.uint(appearance.glow_color));
                        let glow_mismatch = branch(&mut code, 0x14);
                        literal(&mut code, field, rule, &mut constants);
                        code.push(0x48);
                        let end = code.len();
                        for at in [
                            Some(null),
                            Some(mismatch),
                            color_mismatch,
                            Some(glow_mismatch),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            bind(&mut code, at, end)?;
                        }
                    }
                }
            }
        }
        if added_scope {
            // Restore the original scope depth before entering the intact body.
            code.push(0x1d); // popscope
        }
        code.extend_from_slice(&original[prologue..]);
        let mut replacement = Vec::new();
        for n in [
            body.id,
            body.stack.max(6),
            body.locals,
            body.init_scope,
            body.max_scope.max(body.init_scope + usize::from(added_scope)),
            code.len(),
        ] {
            put(&mut replacement, n);
        }
        replacement.extend(code);
        replacement.extend_from_slice(&data[body.code.end..body.span.end]);
        edits.push((body.span.clone(), replacement));
    }
    let mut pool = Vec::new();
    put(&mut pool, uints.len());
    pool.extend_from_slice(&data[abc.uints.entries..abc.uints.span.end]);
    for value in &uints[abc.uints.count.max(1)..] {
        put(&mut pool, *value as usize);
    }
    edits.push((abc.uints.span.clone(), pool));
    let mut pool = Vec::new();
    put(&mut pool, strings.len());
    pool.extend_from_slice(&data[abc.strings.entries..abc.strings.span.end]);
    for value in &strings[abc.strings.count.max(1)..] {
        put(&mut pool, value.len());
        pool.extend(value.as_bytes());
    }
    edits.push((abc.strings.span.clone(), pool));
    edits.sort_by_key(|(range, _)| range.start);
    if edits.windows(2).any(|pair| pair[0].0.end > pair[1].0.start) {
        return Err("Overlapping ABC edits".into());
    }
    let mut output = data.to_vec();
    for (range, bytes) in edits.into_iter().rev() {
        output.splice(range, bytes);
    }
    let check = Abc::parse(&output)?;
    if check.methods.len() != abc.methods.len()
        || check.classes.len() != abc.classes.len()
        || check.bodies.len() != abc.bodies.len()
    {
        return Err("Title ABC verification failed".into());
    }
    Ok(Some((output, jobs.len())))
}

#[path = "rank_abc.rs"]
mod rank_abc;
use super::RankPick;
pub(super) use rank_abc::patch as patch_ranks;
