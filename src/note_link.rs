use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use url::Url;

const OPEN_NOTE: &str = "boar://x-callback-url/open-note";

#[derive(Debug, PartialEq, Eq)]
pub struct NoteLink {
    pub id: String,
    pub workspace: Option<String>,
}

impl NoteLink {
    pub fn url(id: &str, workspace: &str) -> String {
        let mut url = Url::parse(OPEN_NOTE).expect("valid note link base");
        url.query_pairs_mut()
            .append_pair("id", id)
            .append_pair("workspace", workspace);
        url.into()
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let url = Url::parse(raw).ok()?;
        if url.scheme() != "boar"
            || url.host_str() != Some("x-callback-url")
            || url.path() != "/open-note"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        let (mut id, mut workspace) = (None, None);
        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "id" if id.is_none() && !value.is_empty() => id = Some(value.into_owned()),
                "workspace" if workspace.is_none() && crate::model::valid_workspace_id(&value) => {
                    workspace = Some(value.into_owned());
                }
                _ => return None,
            }
        }
        Some(Self { id: id?, workspace })
    }
}

/// Keep a single writer per library and deliver the latest activation to it.
pub struct Inbox {
    directory: PathBuf,
    _lock: File,
}

impl Inbox {
    pub fn start(directory: PathBuf, url: Option<&str>) -> io::Result<Option<Self>> {
        fs::create_dir_all(&directory)?;
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("instance.lock"))?;
        let acquired = match lock.try_lock() {
            Ok(()) => true,
            Err(TryLockError::WouldBlock) => false,
            Err(TryLockError::Error(error)) => return Err(error),
        };
        if let Some(url) = url {
            publish(&directory, url)?;
        }
        Ok(acquired.then_some(Self {
            directory,
            _lock: lock,
        }))
    }

    pub fn take(&self) -> Option<NoteLink> {
        let claimed = self.directory.join("opening-note");
        // Claim the link atomically so a new activation can arrive during the read.
        fs::rename(self.directory.join("open-note"), &claimed).ok()?;
        let raw = fs::read_to_string(&claimed);
        let _ = fs::remove_file(claimed);
        NoteLink::parse(&raw.ok()?)
    }
}

fn publish(directory: &Path, url: &str) -> io::Result<()> {
    let mut pending = tempfile::NamedTempFile::new_in(directory)?;
    pending.write_all(url.as_bytes())?;
    pending.persist(directory.join("open-note"))?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub mod mac {
    use super::*;
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass};
    use objc2_app_kit::NSApplicationWillFinishLaunchingNotification;
    use objc2_foundation::{
        NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter,
    };

    const GET_URL: u32 = u32::from_be_bytes(*b"GURL");

    define_class!(
        // SAFETY: NSObject has no subclassing requirements.
        #[unsafe(super = NSObject)]
        #[ivars = PathBuf]
        pub struct UrlHandler;

        impl UrlHandler {
            #[unsafe(method(registerUrlHandler:))]
            fn register_url_handler(&self, _notification: &NSNotification) {
                let manager = NSAppleEventManager::sharedAppleEventManager();
                // SAFETY: The handler implements the selector with two descriptor arguments.
                unsafe {
                    let _: () = msg_send![
                        &*manager,
                        setEventHandler: self,
                        andSelector: sel!(handleUrl:reply:),
                        forEventClass: GET_URL,
                        andEventID: GET_URL
                    ];
                }
            }

            #[unsafe(method(handleUrl:reply:))]
            fn handle_url(&self, event: &NSAppleEventDescriptor, _reply: Option<&NSAppleEventDescriptor>) {
                let keyword = u32::from_be_bytes(*b"----");
                // SAFETY: This selector takes an AEKeyword and returns an optional descriptor.
                let direct: Option<Retained<NSAppleEventDescriptor>> =
                    unsafe { msg_send![event, paramDescriptorForKeyword: keyword] };
                if let Some(url) = direct.and_then(|descriptor| descriptor.stringValue()) {
                    let url = url.to_string();
                    if NoteLink::parse(&url).is_some() {
                        if let Err(error) = publish(self.ivars(), &url) {
                            eprintln!("Could not open note link: {error}");
                        }
                    }
                }
            }
        }
    );

    pub fn install(inbox: &Inbox) -> Retained<UrlHandler> {
        // SAFETY: Initialize the NSObject subclass and observe launch with its notification selector.
        unsafe {
            let handler: Retained<UrlHandler> = msg_send![
                super(UrlHandler::alloc().set_ivars(inbox.directory.clone())),
                init
            ];
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &*handler,
                sel!(registerUrlHandler:),
                Some(NSApplicationWillFinishLaunchingNotification),
                None,
            );
            handler
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_and_forwards_note_links_to_the_library_owner() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let primary = Inbox::start(path.into(), None).unwrap().unwrap();
        let url = NoteLink::url("note & #1", "default");
        assert!(Inbox::start(path.into(), Some(&url)).unwrap().is_none());
        assert_eq!(
            primary.take(),
            Some(NoteLink {
                id: "note & #1".into(),
                workspace: Some("default".into())
            })
        );
        assert_eq!(primary.take(), None);
        assert!(NoteLink::parse("bear://x-callback-url/open-note?id=test").is_none());
        assert!(NoteLink::parse("boar://x-callback-url/open-note?id=test&id=other").is_none());
        assert!(NoteLink::parse("boar://x-callback-url/open-note?id=test&workspace=..").is_none());
    }
}
