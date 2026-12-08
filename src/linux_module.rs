//! Linux kernel module metadata of a relocatable ELF object (`.ko`).
//!
//! A module carries what `modinfo` prints and what the kernel needs to load
//! it in sections of the object itself:
//!
//! - `.modinfo`: `key=value` strings, NUL-separated (`license`, `alias`,
//!   `depends`, `vermagic`, ...), in the order the build wrote them;
//! - `__ksymtab*` sections: one `struct kernel_symbol` per exported symbol,
//!   whose fields are relocations to the exported symbol and to its name in
//!   `__ksymtab_strings`. The section names the export macro: `__ksymtab`
//!   for `EXPORT_SYMBOL`, `__ksymtab_gpl` for `EXPORT_SYMBOL_GPL`, and so on;
//!   a module built with one section per export names them `___ksymtab+NAME`
//!   and `___ksymtab_gpl+NAME`;
//! - `.gnu.linkonce.this_module`: the `struct module` record, whose init and
//!   exit fields are relocations to `init_module` and `cleanup_module`, the
//!   aliases `module_init` and `module_exit` give the module's functions.
//!
//! Everything reported is read from the object: string bytes, symbol names
//! and relocation targets. Field offsets inside `struct kernel_symbol` and
//! `struct module` depend on the kernel version and configuration, so they
//! are not assumed: exports are the relocations inside each
//! `__ksymtab_NAME` symbol's extent, and the entries are the relocations
//! of `struct module` that name `init_module` and `cleanup_module`.

use object::read::{Object, ObjectSection, ObjectSymbol, Relocation, RelocationTarget};
use object::{ObjectKind, SectionIndex, SymbolKind, SymbolSection};
use serde::Serialize;

const MAX_MODINFO_FIELDS: usize = 4096;
const MAX_EXPORTS: usize = 65_536;
const MAX_TEXT_BYTES: usize = 4096;

/// The module metadata of one object.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LinuxModule {
    /// `.modinfo` fields in file order.
    pub modinfo: Vec<ModinfoField>,
    /// Exported symbols in section and entry order.
    pub exports: Vec<ModuleExport>,
    /// The module's initialization function (`module_init`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init: Option<ModuleEntry>,
    /// The module's exit function (`module_exit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit: Option<ModuleEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModinfoField {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleExport {
    /// The name the kernel exports, read from `__ksymtab_strings`.
    pub name: String,
    /// The object symbol the entry's value relocation names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// The export macro: `EXPORT_SYMBOL`, `EXPORT_SYMBOL_GPL`,
    /// `EXPORT_SYMBOL_GPL_FUTURE`, `EXPORT_UNUSED_SYMBOL` or
    /// `EXPORT_UNUSED_SYMBOL_GPL`. Kernels with a `__kflagstab` (7.0 and
    /// later) keep every export in `__ksymtab` and mark GPL-only ones with
    /// bit 0 of the symbol's flag byte (`KSYM_FLAG_GPL_ONLY`).
    pub kind: &'static str,
    /// The symbol namespace (`EXPORT_SYMBOL_NS`), when the entry names a
    /// non-empty one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub section: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleEntry {
    /// `init_module` or `cleanup_module`.
    pub symbol: String,
    /// Another function symbol at the same section and offset: the name the
    /// module's source gave the function. Absent when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    pub section: String,
    /// Offset in `section`.
    pub offset: u64,
    /// `this_module`: named by a relocation of `struct module`; `symbol`:
    /// only the defined symbol was found.
    pub evidence: &'static str,
}

impl LinuxModule {
    /// The value of the first `.modinfo` field named `key`.
    pub fn field(&self, key: &str) -> Option<&str> {
        self.modinfo
            .iter()
            .find(|field| field.key == key)
            .map(|field| field.value.as_str())
    }
}

/// The module metadata of a relocatable ELF object, or `None` when it is not
/// a Linux kernel module (no `.modinfo` and no `.gnu.linkonce.this_module`)
/// or not a relocatable ELF object.
pub fn read(bytes: &[u8]) -> Option<LinuxModule> {
    let file = object::File::parse(bytes).ok()?;
    if file.format() != object::BinaryFormat::Elf || file.kind() != ObjectKind::Relocatable {
        return None;
    }
    let modinfo_section = file.section_by_name(".modinfo");
    let this_module = file.section_by_name(".gnu.linkonce.this_module");
    if modinfo_section.is_none() && this_module.is_none() {
        return None;
    }
    let mut module = LinuxModule::default();
    if let Some(section) = modinfo_section {
        match section.data() {
            Ok(data) => module.modinfo = modinfo_fields(data, &mut module.warnings),
            Err(error) => module
                .warnings
                .push(format!(".modinfo could not be read: {error}")),
        }
    }
    module.exports = exports(&file, &mut module.warnings);
    let (init, exit) = entries(&file, this_module.as_ref());
    module.init = init;
    module.exit = exit;
    Some(module)
}

fn text(bytes: &[u8]) -> String {
    let bytes = &bytes[..bytes.len().min(MAX_TEXT_BYTES)];
    String::from_utf8_lossy(bytes).into_owned()
}

/// The NUL-terminated string at `offset` of `data`.
fn c_string(data: &[u8], offset: u64) -> Option<String> {
    let rest = data.get(usize::try_from(offset).ok()?..)?;
    let end = rest.iter().position(|&byte| byte == 0)?;
    Some(text(&rest[..end]))
}

fn modinfo_fields(data: &[u8], warnings: &mut Vec<String>) -> Vec<ModinfoField> {
    let mut fields = Vec::new();
    for raw in data.split(|&byte| byte == 0).filter(|raw| !raw.is_empty()) {
        if fields.len() == MAX_MODINFO_FIELDS {
            warnings.push(format!(
                ".modinfo has more than {MAX_MODINFO_FIELDS} fields; the first are listed"
            ));
            break;
        }
        let raw = text(raw);
        match raw.split_once('=') {
            Some((key, value)) => fields.push(ModinfoField {
                key: key.to_owned(),
                value: value.to_owned(),
            }),
            None => warnings.push(format!(".modinfo string without '=': {raw:?}")),
        }
    }
    fields
}

/// The export macro of a `__ksymtab*` section name, or `None` for any other
/// section (`__ksymtab_strings` included).
fn export_kind(section: &str) -> Option<&'static str> {
    let rest = section.trim_start_matches('_').strip_prefix("ksymtab")?;
    let suffix = rest.split('+').next().unwrap_or_default();
    Some(match suffix {
        "" => "EXPORT_SYMBOL",
        "_gpl" => "EXPORT_SYMBOL_GPL",
        "_gpl_future" => "EXPORT_SYMBOL_GPL_FUTURE",
        "_unused" => "EXPORT_UNUSED_SYMBOL",
        "_unused_gpl" => "EXPORT_UNUSED_SYMBOL_GPL",
        _ => return None,
    })
}

/// A relocation's addend: explicit (RELA) or the field it patches (REL).
fn addend(data: &[u8], offset: u64, relocation: &Relocation) -> i64 {
    if !relocation.has_implicit_addend() {
        return relocation.addend();
    }
    let width = match relocation.size() {
        32 => 4,
        64 => 8,
        _ => return 0,
    };
    let field = usize::try_from(offset)
        .ok()
        .and_then(|at| data.get(at..at.checked_add(width)?));
    match field {
        Some(raw) if width == 4 => i64::from(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
        Some(raw) => i64::from_le_bytes(raw.try_into().unwrap_or([0; 8])),
        None => 0,
    }
}

/// The section a relocation's target symbol lies in, with the symbol.
fn target<'data, 'file>(
    file: &'file object::File<'data>,
    relocation: &Relocation,
) -> Option<object::Symbol<'data, 'file>> {
    match relocation.target() {
        RelocationTarget::Symbol(index) => file.symbol_by_index(index).ok(),
        _ => None,
    }
}

/// The defined, named, non-section symbol at `offset` of `section`,
/// preferring a function and a name that is not `avoid`.
fn symbol_at(
    file: &object::File<'_>,
    section: SectionIndex,
    offset: u64,
    avoid: &str,
) -> Option<String> {
    file.symbols()
        .filter(|symbol| {
            symbol.section() == SymbolSection::Section(section)
                && symbol.address() == offset
                && symbol.kind() != SymbolKind::Section
                && !symbol.name().unwrap_or_default().is_empty()
                && !symbol.name().unwrap_or_default().starts_with('$')
                && symbol.name().ok() != Some(avoid)
        })
        .max_by_key(|symbol| (symbol.kind() == SymbolKind::Text, symbol.is_local()))
        .and_then(|symbol| symbol.name().ok().map(str::to_owned))
}

fn exports(file: &object::File<'_>, warnings: &mut Vec<String>) -> Vec<ModuleExport> {
    let strings = file.section_by_name("__ksymtab_strings");
    let strings_index = strings.as_ref().map(ObjectSection::index);
    let strings_data = strings
        .as_ref()
        .and_then(|section| section.data().ok())
        .unwrap_or_default();
    let mut found = Vec::new();
    for section in file.sections() {
        let Ok(section_name) = section.name() else {
            continue;
        };
        let Some(kind) = export_kind(section_name) else {
            continue;
        };
        let data = section.data().unwrap_or_default();
        let relocations: Vec<(u64, Relocation)> = section.relocations().collect();
        // Each `__ksymtab_NAME` symbol spans one `struct kernel_symbol`.
        let mut entries: Vec<(u64, u64, String)> = file
            .symbols()
            .filter(|symbol| symbol.section() == SymbolSection::Section(section.index()))
            .filter_map(|symbol| {
                let name = symbol.name().ok()?.strip_prefix("__ksymtab_")?.to_owned();
                Some((symbol.address(), symbol.size(), name))
            })
            .collect();
        entries.sort();
        for (index, (start, size, symbol_name)) in entries.iter().enumerate() {
            // A zero size reaches to the next entry or the section end.
            let end = if *size != 0 {
                start + size
            } else {
                entries
                    .get(index + 1)
                    .map_or(section.size(), |(next, _, _)| *next)
            };
            let mut name = None;
            let mut namespace = None;
            let mut symbol = None;
            for (offset, relocation) in relocations
                .iter()
                .filter(|(offset, _)| (*start..end).contains(offset))
            {
                let Some(target) = target(file, relocation) else {
                    continue;
                };
                let addend = addend(data, *offset, relocation);
                let in_strings = strings_index
                    .is_some_and(|index| target.section() == SymbolSection::Section(index));
                if in_strings {
                    // The name, then (5.4 and later) the namespace.
                    let at = target.address().wrapping_add_signed(addend);
                    let text = c_string(strings_data, at);
                    if name.is_none() {
                        name = text;
                    } else if namespace.is_none() {
                        namespace = text.filter(|text| !text.is_empty());
                    }
                } else if symbol.is_none() {
                    symbol = if target.kind() == SymbolKind::Section {
                        target.section_index().and_then(|section| {
                            symbol_at(
                                file,
                                section,
                                target.address().wrapping_add_signed(addend),
                                "",
                            )
                        })
                    } else {
                        target.name().ok().map(str::to_owned)
                    };
                }
            }
            if found.len() == MAX_EXPORTS {
                warnings.push(format!(
                    "the module has more than {MAX_EXPORTS} exports; the first are listed"
                ));
                return found;
            }
            let kind = match flag_byte(file, symbol_name) {
                Some(flags) if flags & 1 != 0 => "EXPORT_SYMBOL_GPL",
                Some(_) => "EXPORT_SYMBOL",
                None => kind,
            };
            found.push(ModuleExport {
                name: name.unwrap_or_else(|| symbol_name.clone()),
                symbol,
                kind,
                namespace,
                section: section_name.to_owned(),
            });
        }
    }
    found
}

/// The `__kflagstab` byte of the export `name` (`__flags_NAME`), when the
/// module has one.
fn flag_byte(file: &object::File<'_>, name: &str) -> Option<u8> {
    let wanted = format!("__flags_{name}");
    let symbol = file
        .symbols()
        .find(|symbol| symbol.name().ok() == Some(wanted.as_str()))?;
    let section = file.section_by_index(symbol.section_index()?).ok()?;
    let data = section.data().ok()?;
    data.get(usize::try_from(symbol.address()).ok()?).copied()
}

fn entries(
    file: &object::File<'_>,
    this_module: Option<&object::Section<'_, '_>>,
) -> (Option<ModuleEntry>, Option<ModuleEntry>) {
    let named = |alias: &str| -> Option<ModuleEntry> {
        let referenced = this_module.is_some_and(|section| {
            section.relocations().any(|(_, relocation)| {
                target(file, &relocation).is_some_and(|symbol| symbol.name().ok() == Some(alias))
            })
        });
        let symbol = file
            .symbols()
            .find(|symbol| symbol.name().ok() == Some(alias) && symbol.section_index().is_some())?;
        let section = symbol.section_index()?;
        Some(ModuleEntry {
            symbol: alias.to_owned(),
            function: symbol_at(file, section, symbol.address(), alias),
            section: file
                .section_by_index(section)
                .ok()
                .and_then(|section| section.name().ok().map(str::to_owned))
                .unwrap_or_default(),
            offset: symbol.address(),
            evidence: if referenced { "this_module" } else { "symbol" },
        })
    };
    (named("init_module"), named("cleanup_module"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_kinds_follow_the_section_names() {
        assert_eq!(export_kind("__ksymtab"), Some("EXPORT_SYMBOL"));
        assert_eq!(export_kind("__ksymtab_gpl"), Some("EXPORT_SYMBOL_GPL"));
        assert_eq!(export_kind("___ksymtab+demo"), Some("EXPORT_SYMBOL"));
        assert_eq!(
            export_kind("___ksymtab_gpl+demo"),
            Some("EXPORT_SYMBOL_GPL")
        );
        assert_eq!(
            export_kind("__ksymtab_gpl_future"),
            Some("EXPORT_SYMBOL_GPL_FUTURE")
        );
        assert_eq!(
            export_kind("__ksymtab_unused_gpl"),
            Some("EXPORT_UNUSED_SYMBOL_GPL")
        );
        assert_eq!(export_kind("__ksymtab_strings"), None);
        assert_eq!(export_kind(".text"), None);
    }

    #[test]
    fn modinfo_fields_keep_order_and_skip_padding() {
        let mut warnings = Vec::new();
        let fields = modinfo_fields(
            b"license=GPL\0\0\0alias=of:N*T*Cx\0bad\0depends=\0",
            &mut warnings,
        );
        let pairs: Vec<_> = fields
            .iter()
            .map(|field| (field.key.as_str(), field.value.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [("license", "GPL"), ("alias", "of:N*T*Cx"), ("depends", "")]
        );
        assert_eq!(warnings.len(), 1);
    }
}
