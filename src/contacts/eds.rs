// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Thin Evolution Data Server (EDS) D-Bus adapter using `zbus` 5 and GIO `call_sync`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use gtk::gio;
use gtk::glib;
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedValue;

use crate::i18n::i18n;

pub(crate) const SOURCE_MANAGER_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
pub(crate) const SOURCE_MANAGER_IFACE: &str = "org.gnome.evolution.dataserver.SourceManager";
pub(crate) const SOURCE_IFACE: &str = "org.gnome.evolution.dataserver.Source";
pub(crate) const SOURCE_WRITABLE_IFACE: &str = "org.gnome.evolution.dataserver.Source.Writable";
pub(crate) const SOURCE_REMOVABLE_IFACE: &str = "org.gnome.evolution.dataserver.Source.Removable";
pub(crate) const BOOK_FACTORY_PATH: &str = "/org/gnome/evolution/dataserver/AddressBookFactory";
pub(crate) const BOOK_FACTORY_IFACE: &str = "org.gnome.evolution.dataserver.AddressBookFactory";
pub(crate) const BOOK_IFACE: &str = "org.gnome.evolution.dataserver.AddressBook";

static SESSION_BUS: OnceLock<Option<Connection>> = OnceLock::new();
static SOURCES_DEST: OnceLock<Option<String>> = OnceLock::new();
static BOOK_FACTORY_DEST: OnceLock<Option<String>> = OnceLock::new();
static CALENDAR_FACTORY_DEST: OnceLock<Option<String>> = OnceLock::new();

/// Localized message when Evolution Data Server is unreachable.
pub(crate) fn not_available() -> String {
    i18n("Evolution Data Server is not available")
}

/// Shared blocking D-Bus session connection singleton.
pub(crate) fn bus() -> Result<&'static Connection, String> {
    SESSION_BUS
        .get_or_init(|| Connection::session().ok())
        .as_ref()
        .ok_or_else(not_available)
}

/// Generates a 32-character lowercase hexadecimal UUID without hyphens for new EDS sources.
pub(crate) fn new_source_uid() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    let mut out = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn pick_highest_versioned(names: impl Iterator<Item = String>, prefix: &str) -> Option<String> {
    let mut best: Option<(u32, String)> = None;
    for name in names {
        if let Some(suffix) = name.strip_prefix(prefix) {
            if let Ok(ver) = suffix.parse::<u32>() {
                if best.as_ref().is_none_or(|(b, _)| ver > *b) {
                    best = Some((ver, name));
                }
            }
        }
    }
    best.map(|(_, name)| name)
}

fn dest_from_service_files(prefix: &str, needle: &str) -> Option<String> {
    let dir = Path::new("/usr/share/dbus-1/services");
    let entries = std::fs::read_dir(dir).ok()?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.ends_with(".service") || !name_str.contains(needle) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(entry.path()) {
            if let Some(svc_name) =
                buzon_contacts::keyfile::keyfile_value(&text, "D-BUS Service", "Name")
            {
                found.push(svc_name);
            }
        }
    }
    pick_highest_versioned(found.into_iter(), prefix)
}

fn discover_dest(prefix: &str, needle: &str) -> Option<String> {
    if let Ok(conn) = bus() {
        if let Ok(dbus) = DBusProxy::new(conn) {
            let mut candidates = Vec::new();
            if let Ok(list) = dbus.list_names() {
                candidates.extend(list.into_iter().map(|n| n.as_str().to_string()));
            }
            if let Ok(list) = dbus.list_activatable_names() {
                candidates.extend(list.into_iter().map(|n| n.as_str().to_string()));
            }
            if let Some(found) = pick_highest_versioned(candidates.into_iter(), prefix) {
                return Some(found);
            }
        }
    }
    dest_from_service_files(prefix, needle)
}

/// Discovers and memoizes the versioned EDS Sources bus name.
pub(crate) fn sources_dest() -> Option<String> {
    SOURCES_DEST
        .get_or_init(|| {
            discover_dest(
                "org.gnome.evolution.dataserver.Sources",
                "evolution.dataserver.Sources",
            )
        })
        .clone()
}

/// Discovers and memoizes the versioned EDS AddressBookFactory bus name.
pub(crate) fn factory_dest() -> Option<String> {
    BOOK_FACTORY_DEST
        .get_or_init(|| discover_dest("org.gnome.evolution.dataserver.AddressBook", "AddressBook"))
        .clone()
}

/// Discovers and memoizes the versioned EDS CalendarFactory bus name.
pub(crate) fn calendar_factory_dest() -> Option<String> {
    CALENDAR_FACTORY_DEST
        .get_or_init(|| {
            discover_dest(
                "org.gnome.evolution.dataserver.Calendar",
                "evolution.dataserver.Calendar",
            )
        })
        .clone()
}

/// Parses an `ObjectManager.GetManagedObjects` GLib `Variant` reply into `(uid, object_path, data)`.
pub(crate) fn sources_from_reply(reply: &glib::Variant) -> Vec<(String, String, String)> {
    type ManagedMap =
        HashMap<glib::variant::ObjectPath, HashMap<String, HashMap<String, glib::Variant>>>;
    let Some((objects,)) = reply.get::<(ManagedMap,)>() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (path, ifaces) in objects {
        let Some(props) = ifaces.get(SOURCE_IFACE) else {
            continue;
        };
        let Some(uid) = props.get("UID").and_then(|v| v.get::<String>()) else {
            continue;
        };
        let Some(data) = props.get("Data").and_then(|v| v.get::<String>()) else {
            continue;
        };
        out.push((uid, path.as_str().to_string(), data));
    }
    out
}

/// Fetches all EDS sources via GIO `GetManagedObjects` with a 3-second timeout.
pub(crate) fn registry_sources() -> Option<Vec<(String, String, String)>> {
    let dest = sources_dest()?;
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = conn
        .call_sync(
            Some(dest.as_str()),
            SOURCE_MANAGER_PATH,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
        )
        .ok()?;
    Some(sources_from_reply(&reply))
}

/// Opens an EDS address book by UID, returning `(object_path, bus_name)`.
pub(crate) fn open_book(conn: &Connection, uid: &str) -> Result<(String, String), String> {
    let factory = factory_dest().ok_or_else(not_available)?;
    let reply = conn
        .call_method(
            Some(factory.as_str()),
            BOOK_FACTORY_PATH,
            Some(BOOK_FACTORY_IFACE),
            "OpenAddressBook",
            &(uid,),
        )
        .map_err(|e| e.to_string())?;
    let (path, bus_name): (String, String) =
        reply.body().deserialize().map_err(|e| e.to_string())?;
    conn.call_method(
        Some(bus_name.as_str()),
        path.as_str(),
        Some(BOOK_IFACE),
        "Open",
        &(),
    )
    .map_err(|e| e.to_string())?;
    Ok((path, bus_name))
}

/// Closes an opened EDS address book (ignoring errors).
pub(crate) fn close_book(conn: &Connection, path: &str, bus_name: &str) {
    let _ = conn.call_method(Some(bus_name), path, Some(BOOK_IFACE), "Close", &());
}

/// Returns whether an opened EDS address book reports `Writable == true`.
pub(crate) fn book_writable(conn: &Connection, uid: &str) -> bool {
    let Ok((path, bus_name)) = open_book(conn, uid) else {
        return false;
    };
    let writable = conn
        .call_method(
            Some(bus_name.as_str()),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(BOOK_IFACE, "Writable"),
        )
        .ok()
        .and_then(|reply| reply.body().deserialize::<(OwnedValue,)>().ok())
        .and_then(|(val,)| val.downcast_ref::<bool>().ok())
        .unwrap_or(false);
    close_book(conn, &path, &bus_name);
    writable
}

/// Fetches contact UIDs matching an EDS S-expression query from an opened book.
pub(crate) fn book_get_uids(
    conn: &Connection,
    path: &str,
    bus_name: &str,
    sexpr: &str,
) -> Result<Vec<String>, String> {
    let reply = conn
        .call_method(
            Some(bus_name),
            path,
            Some(BOOK_IFACE),
            "GetContactListUids",
            &(sexpr,),
        )
        .map_err(|e| e.to_string())?;
    let (uids,): (Vec<String>,) = reply.body().deserialize().map_err(|e| e.to_string())?;
    Ok(uids)
}

/// Fetches vCard strings matching an EDS S-expression query from an opened book.
pub(crate) fn book_get_list(
    conn: &Connection,
    path: &str,
    bus_name: &str,
    sexpr: &str,
) -> Result<Vec<String>, String> {
    let reply = conn
        .call_method(
            Some(bus_name),
            path,
            Some(BOOK_IFACE),
            "GetContactList",
            &(sexpr,),
        )
        .map_err(|e| e.to_string())?;
    let (vcards,): (Vec<String>,) = reply.body().deserialize().map_err(|e| e.to_string())?;
    Ok(vcards)
}

/// Fetches a single vCard by UID from an opened EDS book.
pub(crate) fn book_get_contact(
    conn: &Connection,
    path: &str,
    bus_name: &str,
    uid: &str,
) -> Result<String, String> {
    let reply = conn
        .call_method(
            Some(bus_name),
            path,
            Some(BOOK_IFACE),
            "GetContact",
            &(uid,),
        )
        .map_err(|e| e.to_string())?;
    let (vcard,): (String,) = reply.body().deserialize().map_err(|e| e.to_string())?;
    Ok(vcard)
}

/// Creates contacts in an opened EDS book, returning their assigned UIDs.
pub(crate) fn book_create_contacts(
    conn: &Connection,
    path: &str,
    bus_name: &str,
    vcards: Vec<String>,
) -> Result<Vec<String>, String> {
    let reply = conn
        .call_method(
            Some(bus_name),
            path,
            Some(BOOK_IFACE),
            "CreateContacts",
            &(vcards, 0u32),
        )
        .map_err(|e| e.to_string())?;
    let (uids,): (Vec<String>,) = reply.body().deserialize().map_err(|e| e.to_string())?;
    Ok(uids)
}

/// Modifies contacts in an opened EDS book.
pub(crate) fn book_modify_contacts(
    conn: &Connection,
    path: &str,
    bus_name: &str,
    vcards: Vec<String>,
) -> Result<(), String> {
    conn.call_method(
        Some(bus_name),
        path,
        Some(BOOK_IFACE),
        "ModifyContacts",
        &(vcards, 0u32),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Removes contacts by UID in an opened EDS book.
pub(crate) fn book_remove_contacts(
    conn: &Connection,
    path: &str,
    bus_name: &str,
    uids: Vec<String>,
) -> Result<(), String> {
    conn.call_method(
        Some(bus_name),
        path,
        Some(BOOK_IFACE),
        "RemoveContacts",
        &(uids, 0u32),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Refreshes an opened EDS address book against its remote server.
pub(crate) fn book_refresh(conn: &Connection, path: &str, bus_name: &str) -> Result<(), String> {
    conn.call_method(Some(bus_name), path, Some(BOOK_IFACE), "Refresh", &())
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Creates a new EDS `.source` entry via `SourceManager.CreateSources`.
pub(crate) fn create_source(uid: &str, data: String) -> Result<(), String> {
    let conn = bus()?;
    let dest = sources_dest().ok_or_else(not_available)?;
    let mut map: HashMap<&str, String> = HashMap::new();
    map.insert(uid, data);
    conn.call_method(
        Some(dest.as_str()),
        SOURCE_MANAGER_PATH,
        Some(SOURCE_MANAGER_IFACE),
        "CreateSources",
        &(map,),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Writes updated `.source` INI data via `Source.Writable.Write`.
pub(crate) fn write_source(path: &str, data: String) -> Result<(), String> {
    let conn = bus()?;
    let dest = sources_dest().ok_or_else(not_available)?;
    conn.call_method(
        Some(dest.as_str()),
        path,
        Some(SOURCE_WRITABLE_IFACE),
        "Write",
        &(data,),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Deletes an EDS `.source` entry via `Source.Removable.Remove`.
pub(crate) fn remove_source(path: &str) -> Result<(), String> {
    let conn = bus()?;
    let dest = sources_dest().ok_or_else(not_available)?;
    conn.call_method(
        Some(dest.as_str()),
        path,
        Some(SOURCE_REMOVABLE_IFACE),
        "Remove",
        &(),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Sends credentials to an EDS source via `Source.InvokeAuthenticate`.
pub(crate) fn invoke_authenticate(
    path: &str,
    username: &str,
    password: &str,
) -> Result<(), String> {
    let conn = bus()?;
    let dest = sources_dest().ok_or_else(not_available)?;
    let mut creds = Vec::new();
    let user = username.trim();
    if !user.is_empty() {
        creds.push(format!("username:{user}"));
    }
    creds.push(format!("password:{password}"));
    conn.call_method(
        Some(dest.as_str()),
        path,
        Some(SOURCE_IFACE),
        "InvokeAuthenticate",
        &(creds,),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Fetches `(reason, cert_pem, cert_errors, error_name, message)` from
/// `Source.GetLastCredentialsRequiredArguments`.
pub(crate) fn last_credentials_args(
    path: &str,
) -> Option<(String, String, String, String, String)> {
    let conn = bus().ok()?;
    let dest = sources_dest()?;
    let reply = conn
        .call_method(
            Some(dest.as_str()),
            path,
            Some(SOURCE_IFACE),
            "GetLastCredentialsRequiredArguments",
            &(),
        )
        .ok()?;
    reply
        .body()
        .deserialize::<(String, String, String, String, String)>()
        .ok()
}

/// Fetches the `ConnectionStatus` property of an EDS source.
pub(crate) fn connection_status(path: &str) -> String {
    let Ok(conn) = bus() else {
        return String::new();
    };
    let Some(dest) = sources_dest() else {
        return String::new();
    };
    Proxy::new(conn, dest.as_str(), path, SOURCE_IFACE)
        .ok()
        .and_then(|proxy| proxy.get_property::<String>("ConnectionStatus").ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::glib::variant::{ObjectPath, ToVariant};

    /// Every caller reads this tuple by position.
    #[test]
    fn a_registry_reply_gives_uid_then_path_then_data() {
        let path = ObjectPath::try_from("/org/example/Source_1").expect("path");
        let props = HashMap::from([("UID", "work".to_variant()), ("Data", "text".to_variant())]);
        let objects = HashMap::from([(path, HashMap::from([(SOURCE_IFACE, props)]))]);
        assert_eq!(
            sources_from_reply(&(objects,).to_variant()),
            vec![(
                "work".to_string(),
                "/org/example/Source_1".to_string(),
                "text".to_string()
            )]
        );
    }
}
