mod ftp;
pub mod mount;
use ic_plugin_api::IcHost;
use ic_plugin_connection::{register, Kind};
use std::os::raw::{c_char, c_int};

pub const KIND: &str = "ftp";
pub const DOCUMENT: &str = include_str!("../documents/ftp.json");
pub const ID: &str = "ic-ftp-fs";
pub const ICON: &str = "ftp.svg";
pub const PICTURE: &[u8] = include_bytes!("../assets/ftp.svg");

include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../version.rs"));

ic_plugin_api::declare_about!("ic-ftp-fs", "FTP", plugins_version!(), "FTP connections");

#[cfg_attr(feature = "export-abi", no_mangle)]
pub extern "C" fn ic_plugin_init(host: *const IcHost, _kind: *const c_char) -> c_int {
    let kind = Kind {
        id: KIND,
        document: DOCUMENT,
        plugin: ID,
        icon: ICON,
        picture: PICTURE,
    };
    unsafe { register::<mount::Ftp>(host, &kind) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ic_plugin_connection::{connection_vtable, Server, Settings};

    #[test]
    fn the_plugin_refuses_a_host_it_does_not_recognise() {
        assert_eq!(
            ic_plugin_init(std::ptr::null(), std::ptr::null()),
            ic_plugin_api::IC_ERR_HOST_UNKNOWN
        );
    }

    #[test]
    fn a_mount_refuses_settings_that_name_no_server() {
        for json in ["{}", r#"{"user":"ivan"}"#, r#"{"host":""}"#] {
            let settings = Settings::parse(json.as_bytes()).unwrap();
            assert!(mount::Ftp::open(&settings).is_none(), "opened on {json}");
        }
    }

    #[test]
    fn a_mount_defaults_the_port_and_the_anonymous_user_the_way_ftp_does() {
        let settings = Settings::parse(br#"{"host":"ftp.example.org"}"#).unwrap();
        assert!(
            mount::Ftp::open(&settings).is_some(),
            "a host alone is enough for anonymous ftp"
        );
    }

    #[test]
    fn the_server_is_mounted_whole_whatever_the_start_folder_says() {
        let cfg = crate::ftp::Config {
            host: "ftp.example.org".to_string(),
            port: 21,
            user: "ivan".to_string(),
            pass: String::new(),
            connect_timeout: None,
            request_timeout: None,
        };
        assert_eq!(cfg.resolve("").as_deref(), Ok("/"));
        assert_eq!(cfg.resolve("/").as_deref(), Ok("/"));
        assert_eq!(cfg.resolve("docs").as_deref(), Ok("/docs"));
        assert_eq!(cfg.resolve("/var/www/docs").as_deref(), Ok("/var/www/docs"));
    }

    #[test]
    fn the_filesystem_side_offers_every_operation_a_server_supports() {
        let table = mount::Ftp::vtable();
        assert!(table.write.is_some());
        assert!(table.create_dir.is_some());
        assert!(table.remove.is_some());
        assert!(table.rename.is_some());
    }

    #[test]
    fn a_failure_is_handed_over_once_and_then_forgotten() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let settings = format!(r#"{{"host":"127.0.0.1","port":"{port}"}}"#);
        let fs = mount::Ftp::vtable();
        let open = connection_vtable::<mount::Ftp>(&fs).open;
        let handle = open(
            settings.as_ptr(),
            settings.len() as u64,
            std::ptr::null_mut(),
        );
        assert!(!handle.is_null());
        assert!((fs.last_error)(handle).is_null(), "nothing has failed yet");
        assert_eq!((fs.list)(handle, c"/".as_ptr()).count, 0);
        assert!(
            !(fs.last_error)(handle).is_null(),
            "the failed listing gave no reason"
        );
        assert!(
            (fs.last_error)(handle).is_null(),
            "the same failure was reported twice"
        );
        (fs.close)(handle);
    }
}
