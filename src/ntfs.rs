use anyhow::{Result, ensure};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*},
};

pub fn open(path: &Path, access: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}
pub fn info(f: &File) -> io::Result<i64> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(((i.nFileIndexHigh as i64) << 32) | i.nFileIndexLow as i64)
}
pub fn journal(root: &Path) -> Result<(i64, i64, i64)> {
    let file = open(root, FILE_READ_ATTRIBUTES)?;
    let mut data = [0i64; 16];
    let mut n = 0;
    if unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_QUERY_USN_JOURNAL,
            std::ptr::null(),
            0,
            data.as_mut_ptr().cast(),
            128,
            &mut n,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(n >= 24, "Short journal header");
    Ok((data[0], data[1], data[2]))
}
#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub frn: i64,
    pub kind: i64,
    pub size: i64,
    pub allocated: i64,
    pub modified: i64,
}
pub fn entries(
    file: &File,
    buf: &mut [u64],
    mut emit: impl FnMut(Entry) -> Result<()>,
) -> Result<()> {
    let bytes = std::mem::size_of_val(buf);
    loop {
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdBothDirectoryInfo,
                buf.as_mut_ptr().cast(),
                bytes as u32,
            )
        } == 0
        {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(18) {
                break;
            }
            return Err(e.into());
        }
        let mut pos = 0;
        loop {
            ensure!(
                pos + std::mem::size_of::<FILE_ID_BOTH_DIR_INFO>() <= bytes && pos % 8 == 0,
                "Invalid directory record"
            );
            // Windows supplies aligned, variable-length records in this caller-owned buffer.
            let row = unsafe { &*buf.as_ptr().add(pos / 8).cast::<FILE_ID_BOTH_DIR_INFO>() };
            let len = row.FileNameLength as usize;
            let start = pos + std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            ensure!(start + len <= bytes && len % 2 == 0, "Invalid name length");
            let units = unsafe {
                std::slice::from_raw_parts(buf.as_ptr().cast::<u16>().add(start / 2), len / 2)
            };
            let name = String::from_utf16(units).unwrap_or_default();
            if name != "." && name != ".." {
                let kind = if row.FileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
                    0
                } else if row.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
                    && row.EaSize & 0x20000000 != 0
                {
                    2
                } else {
                    1
                };
                emit(Entry {
                    frn: row.FileId,
                    name,
                    kind,
                    size: row.EndOfFile,
                    allocated: row.AllocationSize.max(0),
                    modified: row.LastWriteTime / 10000000 - 11644473600,
                })?;
            }
            if row.NextEntryOffset == 0 {
                break;
            }
            pos += row.NextEntryOffset as usize;
        }
    }
    Ok(())
}

/// Non-elevated NTFS returns file references but strips names. Refresh each
/// affected parent once, including both sides of a move.
pub fn changed(
    root: &Path,
    journal: i64,
    cursor: i64,
) -> Result<(i64, std::collections::BTreeSet<i64>)> {
    let file = open(root, FILE_READ_ATTRIBUTES)?;
    let req = READ_USN_JOURNAL_DATA_V1 {
        StartUsn: cursor,
        ReasonMask: 0x803fffff,
        UsnJournalID: journal as u64,
        MinMajorVersion: 2,
        MaxMajorVersion: 2,
        ..Default::default()
    };
    let mut data = vec![0u8; 262144];
    let mut n = 0;
    if unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
            (&req as *const READ_USN_JOURNAL_DATA_V1).cast(),
            std::mem::size_of_val(&req) as u32,
            data.as_mut_ptr().cast(),
            data.len() as u32,
            &mut n,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(n >= 8, "Short journal read");
    let next = i64::from_le_bytes(data[..8].try_into()?);
    let mut rows = &data[8..n as usize];
    let mut parents = std::collections::BTreeSet::new();
    while !rows.is_empty() {
        ensure!(rows.len() >= 60, "Truncated USN record");
        let size = u32::from_le_bytes(rows[..4].try_into()?) as usize;
        ensure!(
            size >= 60 && size <= rows.len() && rows[4..6] == [2, 0],
            "Unsupported USN record"
        );
        parents.insert(i64::from_le_bytes(rows[16..24].try_into()?));
        rows = &rows[size..];
    }
    Ok((next, parents))
}
