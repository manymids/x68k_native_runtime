//! The drives of a run: a folder of the host, or a disk image (FS-001).
//!
//! Both take the same calls. What only one of them has, such as sectors, is
//! asked of the drive itself.

use std::path::Path;

use crate::image::{DiskImage, ImageFile};
use crate::vfs::{
    self, Create, DosResult, Entry, GuestPath, HostFile, HostFolder, Name, READ_ONLY_FILE,
};

#[derive(Debug)]
pub enum Drive {
    Folder(HostFolder),
    Image(DiskImage),
}

impl From<HostFolder> for Drive {
    fn from(folder: HostFolder) -> Self {
        Self::Folder(folder)
    }
}

impl From<DiskImage> for Drive {
    fn from(image: DiskImage) -> Self {
        Self::Image(image)
    }
}

impl Drive {
    /// A folder of the host is that, and a file is a disk image.
    pub fn new(path: &Path, writable: bool) -> std::io::Result<Self> {
        if std::fs::symlink_metadata(path)?.is_file() {
            return DiskImage::new(path, writable).map(Self::Image);
        }
        HostFolder::new(path, writable).map(Self::Folder)
    }

    /// [`Drive::new`] for all there is: a hard disk has a drive for each part.
    pub fn open_all(path: &Path, writable: bool) -> std::io::Result<Vec<Self>> {
        if std::fs::symlink_metadata(path)?.is_file() {
            let disks = DiskImage::open_all(path, writable)?;
            return Ok(disks.into_iter().map(Self::Image).collect());
        }
        Self::new(path, writable).map(|drive| vec![drive])
    }

    pub fn image(&self) -> Option<&DiskImage> {
        match self {
            Self::Folder(_) => None,
            Self::Image(image) => Some(image),
        }
    }

    pub fn identity_at(&self, path: &GuestPath, name: &[u8]) -> DosResult<(u64, u64)> {
        match self {
            Self::Folder(folder) => folder.identity_at(path, name),
            Self::Image(image) => image.identity_at(path, name),
        }
    }

    pub fn exists_folder(&self, path: &GuestPath) -> bool {
        match self {
            Self::Folder(folder) => folder.exists_folder(path),
            Self::Image(image) => image.exists_folder(path),
        }
    }

    /// `bits` are those a folder of the host cannot keep. An image has its own.
    pub fn stat(&self, path: &GuestPath, name: &[u8], bits: Option<u8>) -> DosResult<Entry> {
        match self {
            Self::Folder(folder) => folder.stat(path, name, bits),
            Self::Image(image) => image.stat(path, name),
        }
    }

    pub fn entries(
        &self,
        path: &GuestPath,
        bits: impl Fn(&[u8]) -> Option<u8>,
    ) -> DosResult<Vec<Entry>> {
        match self {
            Self::Folder(folder) => folder.entries(path, bits),
            Self::Image(image) => image.entries(path),
        }
    }

    /// `now` is the time a new file gets.
    pub fn open(
        &self,
        path: &GuestPath,
        name: &[u8],
        write: bool,
        create: Create,
        now: u32,
    ) -> DosResult<DriveFile> {
        match self {
            Self::Folder(folder) => folder
                .open(path, name, write, create, now)
                .map(DriveFile::Host),
            Self::Image(image) => image
                .open(path, name, write, create, now)
                .map(DriveFile::Image),
        }
    }

    pub fn make_folder(&self, path: &GuestPath, name: &[u8], now: u32) -> DosResult {
        match self {
            Self::Folder(folder) => folder.make_folder(path, name, now),
            Self::Image(image) => image.make_folder(path, name, now),
        }
    }

    pub fn remove_folder(&self, path: &GuestPath, name: &[u8]) -> DosResult {
        match self {
            Self::Folder(folder) => folder.remove_folder(path, name),
            Self::Image(image) => image.remove_folder(path, name),
        }
    }

    pub fn delete(&self, path: &GuestPath, name: &[u8]) -> DosResult {
        match self {
            Self::Folder(folder) => folder.delete(path, name),
            Self::Image(image) => image.delete(path, name),
        }
    }

    pub fn rename(&self, from: (&GuestPath, &[u8]), to: (&GuestPath, &[u8])) -> DosResult {
        match self {
            Self::Folder(folder) => folder.rename(from, to),
            Self::Image(image) => image.rename(from, to),
        }
    }

    /// Set what the drive can keep of the attributes.
    pub fn set_attributes(&self, path: &GuestPath, name: &[u8], bits: u8) -> DosResult {
        match self {
            Self::Folder(folder) => folder.set_read_only(path, name, bits & READ_ONLY_FILE != 0),
            Self::Image(image) => image.set_attributes(path, name, bits),
        }
    }
}

/// A file of a drive that the guest has open.
#[derive(Debug)]
pub enum DriveFile {
    Host(HostFile),
    Image(ImageFile),
}

impl DriveFile {
    pub fn identity(&self) -> Option<(u64, u64)> {
        match self {
            Self::Host(file) => file.identity(),
            Self::Image(file) => file.identity(),
        }
    }

    pub fn drive(&self) -> u8 {
        match self {
            Self::Host(file) => file.drive(),
            Self::Image(file) => file.drive(),
        }
    }

    pub fn place(&self) -> Option<(&GuestPath, &Name)> {
        match self {
            Self::Host(file) => file.place(),
            Self::Image(file) => file.place(),
        }
    }

    pub fn unpin(&mut self) {
        if let Self::Host(file) = self {
            file.unpin();
        }
    }

    pub fn suspend(&mut self) -> Option<u64> {
        match self {
            Self::Host(file) => file.suspend(),
            Self::Image(file) => Some(file.stands()),
        }
    }

    pub fn settle(&mut self, drive: &Drive, folder: GuestPath, name: Name, stood: Option<u64>) {
        match (self, drive) {
            (Self::Host(file), Drive::Folder(drive)) => file.settle(drive, folder, name, stood),
            (Self::Image(file), Drive::Image(drive)) => file.settle(drive, folder, name),
            // A file is only ever settled on the drive it is on.
            _ => {}
        }
    }

    pub fn forget_name(&mut self) {
        match self {
            Self::Host(file) => file.forget_name(),
            Self::Image(file) => file.forget_name(),
        }
    }

    pub fn modified(&mut self) -> DosResult<u32> {
        match self {
            Self::Host(file) => file.modified(),
            Self::Image(file) => Ok(file.modified()),
        }
    }

    pub fn set_modified(&mut self, time: u32) -> DosResult {
        match self {
            Self::Host(file) => file.set_modified(time),
            Self::Image(file) => file.set_modified(time),
        }
    }

    pub fn read(&mut self, buffer: &mut [u8]) -> DosResult<usize> {
        match self {
            Self::Host(file) => vfs::read(file, buffer),
            Self::Image(file) => file.read(buffer),
        }
    }

    /// How much was written. A full image takes less than was asked.
    pub fn write(&mut self, data: &[u8]) -> DosResult<usize> {
        match self {
            Self::Host(file) => vfs::write(file, data),
            Self::Image(file) => file.write(data),
        }
    }

    pub fn truncate_here(&mut self) -> DosResult {
        match self {
            Self::Host(file) => vfs::truncate_here(file),
            Self::Image(file) => file.truncate_here(),
        }
    }

    pub fn seek(&mut self, offset: i32, from: u16) -> DosResult<u32> {
        match self {
            Self::Host(file) => vfs::seek(file, offset, from),
            Self::Image(file) => file.seek(offset, from),
        }
    }
}
