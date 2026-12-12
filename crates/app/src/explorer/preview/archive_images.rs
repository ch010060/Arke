use super::{Preview, PreviewBody, pane::PreviewPane};
use arke_core::archive::{ArchiveKind, ArchiveListing, archive_kind};
use gpui::{Context, RenderImage};
use std::{path::Path, sync::Arc};

pub(crate) struct ArchiveView {
    listing: ArchiveListing,
    kind: Option<ArchiveKind>,
    pub(crate) pictures: ListPictures,
}

#[derive(Default)]
pub(crate) struct ListPictures {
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
            pictures: ListPictures::default(),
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
                    && item
                        .path
                        .rsplit_once('.')
                        .is_some_and(|(_, ext)| supported_image(&ext.to_ascii_lowercase()))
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

pub(super) fn folder_picture(entry: &arke_core::Entry) -> bool {
    !entry.is_dir_like()
        && !entry.is_link()
        && !entry.is_cloud_placeholder()
        && entry.size > 0
        && entry.size <= arke_core::filetype::MAX_THUMBNAIL_SOURCE
        && !entry.name.starts_with("._")
        && supported_image(entry.extension())
}

fn supported_image(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "ico" | "avif"
    )
}

enum Source {
    Archive(ArchiveKind, String),
    Folder(arke_core::Entry),
}

impl PreviewPane {
    pub(crate) fn select_list_image(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Preview { path, body, .. }) = &mut self.preview else {
            return;
        };
        let (view, entry) = match body {
            PreviewBody::Archive(a) if a.picture(ix) => (
                &mut a.pictures,
                Source::Archive(a.kind.unwrap(), a.listing.items[ix].path.clone()),
            ),
            PreviewBody::Folder {
                entries, pictures, ..
            } if entries.get(ix).is_some_and(folder_picture) => {
                (pictures, Source::Folder(entries[ix].clone()))
            }
            _ => return,
        };
        if view.selected == Some(ix) && view.image.is_some() {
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
        let fs = self.services.fs.clone();
        let path = path.clone();
        let generation = self.previewer.generation;
        let shell = self.services.shell.clone();
        let (tx, rx) = flume::bounded(1);
        super::spawn_thread("preview-list-image", move || {
            let image = match entry {
                Source::Archive(kind, name) => {
                    arke_core::archive::preview_member(kind, &path, &name, &|raw| {
                        shell.decode_ansi(raw)
                    })
                    .and_then(|data| decode(&name, &data))
                }
                Source::Folder(file) => match super::load::load_raster(
                    fs.as_ref(),
                    shell.as_ref(),
                    &path.join(file.name.as_ref()),
                    &file,
                ) {
                    super::PreviewData::Image { image, .. } => Some(image),
                    _ => None,
                },
            };
            let _ = tx.send(image);
        });
        cx.spawn(async move |this, cx| {
            let image = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                if this.previewer.generation != generation {
                    return;
                }
                let view = match this.preview.as_mut().map(|p| &mut p.body) {
                    Some(PreviewBody::Archive(a)) => &mut a.pictures,
                    Some(PreviewBody::Folder { pictures, .. }) => pictures,
                    _ => return,
                };
                view.busy = false;
                if let Some(next) = view.selected
                    && next != ix
                {
                    this.select_list_image(next, cx);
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
