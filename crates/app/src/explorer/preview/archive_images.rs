use super::{Preview, PreviewBody, pane::PreviewPane};
use arke_core::archive::{ArchiveKind, ArchiveListing, archive_kind};
use gpui::{Context, RenderImage};
use std::{path::Path, sync::Arc};

pub(crate) struct ArchiveView {
    listing: ArchiveListing,
    kind: Option<ArchiveKind>,
    pub(crate) selected: Option<usize>,
    pub(crate) image: Option<Arc<RenderImage>>,
    pub(super) busy: bool,
}

impl std::ops::Deref for ArchiveView {
    type Target = ArchiveListing;
    fn deref(&self) -> &ArchiveListing {
        &self.listing
    }
}

impl ArchiveView {
    pub(super) fn new(listing: ArchiveListing, path: &Path) -> Self {
        let kind = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(archive_kind)
            .filter(|kind| {
                matches!(
                    kind,
                    ArchiveKind::Zip | ArchiveKind::SevenZip | ArchiveKind::Rar
                ) && !arke_core::remote::is_remote(path)
            });
        Self {
            listing,
            kind,
            selected: None,
            image: None,
            busy: false,
        }
    }

    pub(super) fn picture(&self, ix: usize) -> bool {
        self.kind.is_some()
            && self.items.get(ix).is_some_and(|item| {
                !item.is_dir
                    && !item.path.starts_with("__MACOSX/")
                    && !item
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or_default()
                        .starts_with("._")
                    && item.path.rsplit_once('.').is_some_and(|(_, ext)| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "jpg"
                                | "jpeg"
                                | "png"
                                | "webp"
                                | "gif"
                                | "bmp"
                                | "tif"
                                | "tiff"
                                | "ico"
                                | "avif"
                        )
                    })
            })
    }
    pub(super) fn first(&self) -> Option<usize> {
        (0..self.items.len()).find(|&i| self.picture(i))
    }
}

fn decode(name: &str, bytes: &[u8]) -> Option<Arc<RenderImage>> {
    #[cfg(windows)]
    if name.to_ascii_lowercase().ends_with(".avif") {
        use std::io::{Seek, Write};
        // MOV requires seeking. Use a delete-on-close file, never the archive's path.
        let mut file = tempfile::tempfile().ok()?;
        file.write_all(bytes).ok()?;
        file.rewind().ok()?;
        return crate::media::to_render_image(crate::thumb_host::decode_avif_file(file, 1600)?);
    }
    crate::media::to_render_image(arke_core::thumbs::decode_thumbnail(bytes, 1600).ok()?)
}

impl PreviewPane {
    pub(crate) fn select_archive_image(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Preview {
            path,
            body: PreviewBody::Archive(view),
            ..
        }) = &mut self.preview
        else {
            return;
        };
        let Some(kind) = view.kind else { return };
        if !view.picture(ix) || (view.selected == Some(ix) && view.image.is_some()) {
            return;
        }
        view.selected = Some(ix);
        if let Some(old) = view.image.take() {
            crate::media::drop_image_later(old, cx);
        }
        cx.notify();
        // At most one read per view. Rapid clicks only keep the newest pending selection.
        if view.busy {
            return;
        }
        view.busy = true;
        let name = view.items[ix].path.clone();
        let path = path.clone();
        let generation = self.previewer.generation;
        let shell = self.services.shell.clone();
        let (tx, rx) = flume::bounded(1);
        super::spawn_thread("archive-image", move || {
            let image = arke_core::archive::preview_member(kind, &path, &name, &|raw| {
                shell.decode_ansi(raw)
            })
            .and_then(|data| decode(&name, &data));
            let _ = tx.send(image);
        });
        cx.spawn(async move |this, cx| {
            let image = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                if this.previewer.generation != generation {
                    return;
                }
                let Some(Preview {
                    body: PreviewBody::Archive(view),
                    ..
                }) = &mut this.preview
                else {
                    return;
                };
                view.busy = false;
                if let Some(next) = view.selected
                    && next != ix
                {
                    this.select_archive_image(next, cx);
                } else {
                    view.image = image;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "requires ARKE_IMAGE_FIXTURES with test.zip, test.7z, test.rar and adjacent AVIF decoder"]
fn archive_images_real_formats() {
    let dir = std::path::PathBuf::from(std::env::var_os("ARKE_IMAGE_FIXTURES").unwrap());
    for file in ["test.zip", "test.7z", "test.rar"] {
        let kind = archive_kind(file).unwrap();
        for name in ["01.png", "02.jpg", "03.avif"] {
            let data = arke_core::archive::preview_member(
                kind,
                &dir.join(file),
                name,
                &|_| unreachable!(),
            )
            .unwrap_or_else(|| panic!("{file} / {name}"));
            assert_eq!(data, std::fs::read(dir.join(name)).unwrap());
            assert!(decode(name, &data).is_some(), "{file} / {name}");
        }
    }
}
