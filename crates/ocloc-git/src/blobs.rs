//! Stat-validated reads of unmodified tracked files straight from Git packs.
//!
//! Opening a file is the most expensive per-file step of a working-tree scan on macOS
//! (about 20 µs), and the kernel serializes it across threads. Git already decides "this
//! file is unchanged since checkout" from one `lstat` (the index stat cache behind
//! `git status`). For such a file the blob in the object database holds the same bytes, and
//! every packed blob is reachable through one shared file descriptor per pack.
//!
//! [`WorktreeBlobs::read`] returns bytes only when all of these hold. Otherwise it returns
//! `None` and the caller reads the file itself:
//!
//! - The path is a stage-0 regular file in the index, without the assume-unchanged,
//!   skip-worktree, or intent-to-add flags.
//! - `lstat` matches the index entry: size, mtime, ctime, inode, and device. An entry whose
//!   mtime or ctime is not older than the index file is racily clean and never matches.
//! - The file has the owner and group of the index file, and every read permission bit that
//!   the index file has. This process opened the index file, and the same owner and group
//!   select the same permission class, so the process can read the file too. Access control
//!   lists are not consulted.
//! - The blob is in a pack, is not a `REF_DELTA`, and its size equals the file size. A
//!   line-ending conversion or a Git LFS pointer changes the size.
//! - The blob is not larger than the caller's limit, or than 256 KiB if it is stored as a
//!   delta.
//! - No attribute source assigns `filter`, `ident`, or `working-tree-encoding`. These can
//!   change bytes without changing the size, so one occurrence disables the whole instance.
//!   The sources are the tracked and untracked `.gitattributes` files, `info/attributes`,
//!   every `core.attributesFile`, the user file (`$XDG_CONFIG_HOME/git/attributes`, or
//!   `$HOME/.config/git/attributes`), and the system files of common Git installations.
//!   Sources that are not evaluated disable the instance too: a flagged, staged, or
//!   non-regular tracked `.gitattributes`, `attr.tree`, `GIT_ATTR_SOURCE`, configuration
//!   from the environment, and a repository that is not fully trusted.
//!
//! Memory: about 50 bytes per tracked file. Between reads, no reader buffer keeps more than
//! 64 KiB. Packs are read with `pread`, not mapped.
//!
//! Nothing here writes to the repository, and nothing shells out to `git`.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::{BufRead, BufReader, ErrorKind, Read, Seek};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use gix::zlib::{Decompress, FlushDecompress, Status};

/// Paths per front-coded block.
const BLOCK: usize = 16;
/// The blob is not available from a pack.
const NO_LOC: u64 = u64::MAX;
/// The blob was not looked up yet.
const PENDING: u64 = u64::MAX - 1;
/// A location is `pack << PACK_SHIFT | bound << OFFSET_BITS | offset`. `bound` is an upper
/// bound of the object's packed length in `BOUND_UNIT` bytes; all ones means unknown.
const OFFSET_BITS: u32 = 44;
const OFFSET_MASK: u64 = (1 << OFFSET_BITS) - 1;
const BOUND_BITS: u32 = 12;
const BOUND_MASK: u64 = (1 << BOUND_BITS) - 1;
const BOUND_UNIT: u64 = 8;
const PACK_SHIFT: u32 = OFFSET_BITS + BOUND_BITS;
/// Pack 255 would collide with `NO_LOC` and `PENDING`.
const MAX_PACKS: usize = 255;
const MAX_DELTA_DEPTH: usize = 64;
/// Largest single pack read. Every expressible bound is smaller.
const REFILL: usize = 32 * 1024;
/// Largest object rebuilt from a delta chain, and largest single delta. A chain needs two
/// buffers of this size next to the caller's, so larger files are left to the caller.
const DELTA_MAX: usize = 256 * 1024;
/// Largest sum of the deltas of one chain.
const CHAIN_MAX: usize = 1024 * 1024;
/// Reader buffers above this capacity are released after use.
const KEEP_CAPACITY: usize = 64 * 1024;
/// Path bytes reserved per index entry when the whole work tree is scanned.
const PATH_BYTES: usize = 32;
/// Largest up-front reservation for path bytes.
const PATH_RESERVE_MAX: usize = 16 * 1024 * 1024;
const ATTRIBUTES: &[u8] = b".gitattributes";
/// Attribute and configuration files above this size are not read, and attribute blobs above
/// it are not inflated.
const ATTRIBUTES_MAX: usize = 1 << 20;
/// Attributes that can change working-tree bytes without changing their count.
const UNSAFE_ATTRIBUTES: [&[u8]; 3] = [b"filter", b"ident", b"working-tree-encoding"];
/// System-wide attribute files of common Git installations.
const SYSTEM_ATTRIBUTES: [&str; 6] = [
    "/etc/gitattributes",
    "/usr/local/etc/gitattributes",
    "/opt/homebrew/etc/gitattributes",
    "/opt/local/etc/gitattributes",
    "/Library/Developer/CommandLineTools/usr/etc/gitattributes",
    "/Applications/Xcode.app/Contents/Developer/usr/etc/gitattributes",
];
/// Configuration files of common Git installations that `gix` does not read (it reads
/// `/etc/gitconfig` only). They can set `core.attributesFile`.
const INSTALLATION_CONFIG: [&str; 7] = [
    "/usr/local/etc/gitconfig",
    "/opt/homebrew/etc/gitconfig",
    "/opt/local/etc/gitconfig",
    "/Library/Developer/CommandLineTools/usr/etc/gitconfig",
    "/Library/Developer/CommandLineTools/usr/share/git-core/gitconfig",
    "/Applications/Xcode.app/Contents/Developer/usr/etc/gitconfig",
    "/Applications/Xcode.app/Contents/Developer/usr/share/git-core/gitconfig",
];

type Oid = [u8; 20];
/// Seconds and nanoseconds as the index stores them.
type Stamp = (u32, u32);

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// Stat data of one tracked regular file, as the index recorded it.
#[derive(Clone, Copy)]
struct Meta {
    size: u32,
    mtime: Stamp,
    ctime: Stamp,
    ino: u32,
}

/// Sorted paths, front-coded in blocks, with one `Meta` and one location per path.
#[derive(Default)]
struct Table {
    /// Per path: shared prefix length with the previous path (0 at a block start), rest
    /// length, rest bytes. Lengths are LEB128.
    data: Vec<u8>,
    /// Start of every block in `data`.
    blocks: Vec<u32>,
    meta: Vec<Meta>,
    /// Per path: a location, `NO_LOC`, or `PENDING`.
    loc: Vec<u64>,
}

fn put_len(out: &mut Vec<u8>, mut v: usize) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// `part << shift`, or `None` if a bit would be shifted out of the top.
fn shl_exact(part: u64, shift: u32) -> Option<u64> {
    part.checked_shl(shift).filter(|bits| bits >> shift == part)
}

/// LEB128 length. `None` at the end of `data`, or if the value does not fit.
fn get_len(data: &[u8], at: &mut usize) -> Option<usize> {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let b = *data.get(*at)?;
        *at += 1;
        v |= shl_exact(u64::from(b & 0x7f), shift)?;
        if b & 0x80 == 0 {
            return usize::try_from(v).ok();
        }
        shift += 7;
    }
}

impl Table {
    /// Appends `path`, which must sort after `prev` (the path appended before it).
    fn push(&mut self, prev: &[u8], path: &[u8], meta: Meta, loc: u64) -> Option<()> {
        let shared = if self.meta.len().is_multiple_of(BLOCK) {
            self.blocks.push(u32::try_from(self.data.len()).ok()?);
            0
        } else {
            prev.iter().zip(path).take_while(|(a, b)| a == b).count()
        };
        put_len(&mut self.data, shared);
        put_len(&mut self.data, path.len() - shared);
        self.data.extend_from_slice(&path[shared..]);
        self.meta.push(meta);
        self.loc.push(loc);
        Some(())
    }

    /// First path of the block starting at `at`.
    fn head(&self, at: u32) -> &[u8] {
        let mut at = at as usize + 1;
        let len = get_len(&self.data, &mut at).unwrap_or(0);
        self.data.get(at..at + len).unwrap_or_default()
    }

    /// Index of `key`. `scratch` holds the decoded path.
    fn find(&self, key: &[u8], scratch: &mut Vec<u8>) -> Option<usize> {
        let block = self
            .blocks
            .partition_point(|&at| self.head(at) <= key)
            .checked_sub(1)?;
        let mut at = self.blocks[block] as usize;
        let first = block * BLOCK;
        scratch.clear();
        for i in first..self.meta.len().min(first + BLOCK) {
            let shared = get_len(&self.data, &mut at)?;
            let rest = get_len(&self.data, &mut at)?;
            scratch.truncate(shared);
            scratch.extend_from_slice(self.data.get(at..at + rest)?);
            at += rest;
            match scratch.as_slice().cmp(key) {
                std::cmp::Ordering::Less => {}
                std::cmp::Ordering::Equal => return Some(i),
                std::cmp::Ordering::Greater => return None,
            }
        }
        None
    }

    fn shrink_to_fit(&mut self) {
        self.data.shrink_to_fit();
        self.blocks.shrink_to_fit();
        self.meta.shrink_to_fit();
        self.loc.shrink_to_fit();
    }
}

/// A tracked `.gitattributes` file that applies to the scanned tree.
struct TrackedAttributes {
    path: Vec<u8>,
    meta: Meta,
    oid: Oid,
    racy: bool,
}

/// The parts of the index a scan needs.
struct Index {
    table: Table,
    /// Object id per `table` entry.
    oids: Vec<Oid>,
    attributes: Vec<TrackedAttributes>,
    /// Entries carry nanosecond timestamps.
    nsec: bool,
    /// Owner and group of the index file, and of every `table` entry.
    owner: (u32, u32),
    /// Read permission bits of the index file.
    read_bits: u32,
}

fn checked_stamp_of(sec: i64, nsec: i64) -> Option<Stamp> {
    // Git stores `(unsigned int)` seconds; reject pre-1970 or out-of-range timestamps so a
    // negative value cannot wrap to `u32::MAX` and neutralize racy-git checks.
    Some((u32::try_from(sec).ok()?, u32::try_from(nsec).ok()?))
}

fn ascii_ci_starts_with(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .get(..needle.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(needle))
}

/// True if the file may have changed after Git recorded `m` without a change of its stat
/// data: its mtime or ctime is not older than the index file (`stamp`). Whole seconds when
/// the index has no nanoseconds.
fn racy(m: &Meta, stamp: Stamp, nsec: bool) -> bool {
    if nsec {
        m.mtime >= stamp || m.ctime >= stamp
    } else {
        m.mtime.0 >= stamp.0 || m.ctime.0 >= stamp.0
    }
}

/// Git's offset varint (index v4 path prefixes, `OFS_DELTA` distances).
fn offset_varint(mut next: impl FnMut() -> Option<u8>) -> Option<u64> {
    let mut b = next()?;
    let mut v = u64::from(b & 0x7f);
    while b & 0x80 != 0 {
        b = next()?;
        v = v.checked_add(1)?.checked_mul(128)? | u64::from(b & 0x7f);
    }
    Some(v)
}

/// Type and inflated size from the header of a packed object.
fn object_header(mut next: impl FnMut() -> Option<u8>) -> Option<(u8, u64)> {
    let mut b = next()?;
    let kind = (b >> 4) & 7;
    let mut size = u64::from(b & 0x0f);
    let mut shift = 4;
    while b & 0x80 != 0 {
        b = next()?;
        size |= shl_exact(u64::from(b & 0x7f), shift)?;
        shift += 7;
    }
    Some((kind, size))
}

fn read_byte(r: &mut impl Read) -> Option<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b).ok()?;
    Some(b[0])
}

impl Index {
    /// Parses index versions 2 to 4, keeping regular files below `prefix` that have the
    /// owner and group of the index file and were recorded on device `dev`, and the
    /// `.gitattributes` files that apply to them. `None` for anything unsupported.
    fn load(path: &Path, prefix: &[u8], dev: u32) -> Option<Self> {
        let file = File::open(path).ok()?;
        let md = file.metadata().ok()?;
        let end = md.len().checked_sub(20)?;
        let mut r = BufReader::with_capacity(1 << 16, file);
        let mut head = [0u8; 12];
        r.read_exact(&mut head).ok()?;
        let version = be32(&head[4..]);
        if &head[..4] != b"DIRC" || !(2..=4).contains(&version) {
            return None;
        }
        let mut fixed = [0u8; 62];
        // Every entry takes more than `fixed.len()` bytes, which bounds the entry count.
        let count = usize::try_from(be32(&head[8..])).ok()?;
        if count.checked_mul(fixed.len())? > usize::try_from(md.len()).ok()? {
            return None;
        }
        // A scan of the whole work tree keeps nearly every entry. A subdirectory keeps an
        // unknown share, so its vectors grow on demand.
        let whole = prefix.is_empty();
        let reserve = if whole { count } else { 0 };
        let mut table = Table {
            data: Vec::with_capacity((reserve * PATH_BYTES).min(PATH_RESERVE_MAX)),
            blocks: Vec::with_capacity(reserve.div_ceil(BLOCK)),
            meta: Vec::with_capacity(reserve),
            loc: Vec::with_capacity(reserve),
        };
        let mut oids: Vec<Oid> = Vec::with_capacity(reserve);
        let mut attributes = Vec::new();
        let mut nsec = false;
        let owner = (md.uid(), md.gid());
        let (mut path, mut prev, mut last) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..count {
            r.read_exact(&mut fixed).ok()?;
            let flags = u16::from_be_bytes([fixed[60], fixed[61]]);
            let (mut fixed_len, mut extended) = (fixed.len(), 0u16);
            if flags & 0x4000 != 0 {
                // Extended flags exist from version 3 on.
                if version < 3 {
                    return None;
                }
                let mut e = [0u8; 2];
                r.read_exact(&mut e).ok()?;
                extended = u16::from_be_bytes(e);
                fixed_len += 2;
            }
            std::mem::swap(&mut path, &mut prev);
            if version == 4 {
                let strip = usize::try_from(offset_varint(|| read_byte(&mut r))?).ok()?;
                path.clear();
                path.extend_from_slice(prev.get(..prev.len().checked_sub(strip)?)?);
                r.read_until(0, &mut path).ok()?;
                path.pop_if(|b| *b == 0)?;
            } else {
                path.clear();
                let name_len = usize::from(flags & 0xfff);
                // Entries are NUL-padded to a multiple of 8 bytes (1 to 8 NULs).
                let mut pad = [0u8; 8];
                let read = if name_len < 0xfff {
                    path.resize(name_len, 0);
                    r.read_exact(&mut path).ok()?;
                    0
                } else {
                    r.read_until(0, &mut path).ok()?;
                    path.pop_if(|b| *b == 0)?;
                    1
                };
                let padding = 8 - (fixed_len + path.len()) % 8;
                r.read_exact(&mut pad[..padding - read]).ok()?;
            }
            let field = |i: usize| be32(&fixed[4 * i..]);
            let (ctime, mtime) = ((field(0), field(1)), (field(2), field(3)));
            nsec |= ctime.1 != 0 || mtime.1 != 0;
            let stage = (flags >> 12) & 3;
            let regular = field(6) & 0o170_000 == 0o100_000;
            // Not assume-unchanged (0x8000), skip-worktree or intent-to-add (0x6000).
            let plain = regular && stage == 0 && flags & 0x8000 == 0 && extended & 0x6000 == 0;
            let meta = Meta {
                size: field(9),
                mtime,
                ctime,
                ino: field(5),
            };
            let oid: Oid = fixed[40..60].try_into().ok()?;
            let (dir, name) =
                path.split_at(path.iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1));
            // Any case: a case-insensitive file system finds `.GitAttributes` and
            // differently-cased parent directories too.
            if name.eq_ignore_ascii_case(ATTRIBUTES)
                && (ascii_ci_starts_with(prefix, dir) || ascii_ci_starts_with(dir, prefix))
            {
                // Git reads attributes from the index whatever the flags say, and a sparse
                // checkout leaves no file to vet. Only plain entries are understood here.
                if !plain {
                    return None;
                }
                attributes.push(TrackedAttributes {
                    path: path.clone(),
                    meta,
                    oid,
                    racy: false,
                });
            }
            let same_owner = (field(7), field(8)) == owner;
            if !plain || !same_owner || field(4) != dev || !path.starts_with(prefix) {
                continue;
            }
            // Front coding and binary search need strictly ascending paths.
            if !table.meta.is_empty() && last.as_slice() >= path.as_slice() {
                return None;
            }
            table.push(&last, &path, meta, PENDING)?;
            oids.push(oid);
            last.clone_from(&path);
        }
        // Extensions: an uppercase first letter marks one that is safe to ignore. Split
        // (`link`) and sparse (`sdir`) indexes are not supported.
        let mut pos = r.stream_position().ok()?;
        while pos + 8 <= end {
            let mut ext = [0u8; 8];
            r.read_exact(&mut ext).ok()?;
            let size = u64::from(be32(&ext[4..]));
            if !ext[0].is_ascii_uppercase() || size > end - pos - 8 {
                return None;
            }
            r.seek_relative(i64::try_from(size).ok()?).ok()?;
            pos += 8 + size;
        }
        if pos != end {
            return None;
        }
        let stamp = checked_stamp_of(md.mtime(), md.mtime_nsec())?;
        for (m, loc) in table.meta.iter().zip(&mut table.loc) {
            if racy(m, stamp, nsec) {
                *loc = NO_LOC;
            }
        }
        for a in &mut attributes {
            a.racy = racy(&a.meta, stamp, nsec);
        }
        table.shrink_to_fit();
        Some(Index {
            table,
            oids,
            attributes,
            nsec,
            owner,
            read_bits: md.mode() & 0o444,
        })
    }
}

struct Pack {
    file: File,
    /// Offset of the trailing checksum.
    end: u64,
}

fn read_exact_at(file: &File, buf: &mut [u8], at: u64) -> Option<()> {
    file.read_exact_at(buf, at).ok()
}

/// Object ids read from a pack index per step.
const IDS_PER_READ: usize = 4096;

/// Looks up `wanted` (slots into `oids`, sorted by object id) in one pack index (version 2)
/// and calls `hit(slot, pack offset)` per object found. `None` if the index is unusable.
fn lookup_pack(
    idx: &File,
    idx_len: u64,
    oids: &[Oid],
    wanted: &[u32],
    hit: &mut dyn FnMut(u32, u64),
) -> Option<()> {
    let mut head = [0u8; 8 + 256 * 4];
    read_exact_at(idx, &mut head, 0)?;
    if head[..8] != [0xff, b't', b'O', b'c', 0, 0, 0, 2] {
        return None;
    }
    let fan = |b: usize| u64::from(be32(&head[8 + 4 * b..]));
    let count = fan(255);
    let oid_base = head.len() as u64;
    let offset_base = oid_base + count * 24;
    let large_base = offset_base + count * 4;
    // The pack and index checksums close the file.
    let large_end = idx_len.checked_sub(40).filter(|&e| e >= large_base)?;

    // Merge each fan-out bucket of the sorted id table with the wanted ids of that bucket.
    let mut ids = vec![0u8; 20 * IDS_PER_READ];
    let mut offsets = vec![0u8; 4 * IDS_PER_READ];
    // `(slot, position in the current read)` of the ids found in it.
    let mut found: Vec<(u32, usize)> = Vec::new();
    let mut w = 0;
    while w < wanted.len() {
        let first = usize::from(oids[wanted[w] as usize][0]);
        let group_end =
            w + wanted[w..].partition_point(|&s| usize::from(oids[s as usize][0]) == first);
        let (mut pos, bucket_end) = (if first == 0 { 0 } else { fan(first - 1) }, fan(first));
        if bucket_end < pos || bucket_end > count {
            return None;
        }
        while pos < bucket_end && w < group_end {
            let n = ((bucket_end - pos) as usize).min(IDS_PER_READ);
            let ids = &mut ids[..n * 20];
            read_exact_at(idx, ids, oid_base + pos * 20)?;
            found.clear();
            for (i, id) in ids.as_chunks::<20>().0.iter().enumerate() {
                while w < group_end && oids[wanted[w] as usize] < *id {
                    w += 1;
                }
                while w < group_end && oids[wanted[w] as usize] == *id {
                    found.push((wanted[w], i));
                    w += 1;
                }
            }
            if let (Some(&(_, lo)), Some(&(_, hi))) = (found.first(), found.last()) {
                // Table positions to pack offsets.
                let offsets = &mut offsets[..(hi - lo + 1) * 4];
                read_exact_at(idx, offsets, offset_base + (pos + lo as u64) * 4)?;
                for &(slot, i) in &found {
                    let v = be32(&offsets[(i - lo) * 4..]);
                    let offset = if v & 0x8000_0000 == 0 {
                        u64::from(v)
                    } else {
                        // A large offset must lie in the large offset table, not in the
                        // checksums that follow it.
                        let at = large_base + u64::from(v & 0x7fff_ffff) * 8;
                        if at + 8 > large_end {
                            return None;
                        }
                        let mut large = [0u8; 8];
                        read_exact_at(idx, &mut large, at)?;
                        u64::from_be_bytes(large)
                    };
                    hit(slot, offset);
                }
            }
            pos += n as u64;
        }
        w = group_end;
    }
    Some(())
}

fn is_fd_limit(err: &std::io::Error) -> bool {
    matches!(err.raw_os_error(), Some(libc_code) if libc_code == 24 || libc_code == 23)
        || err.kind() == ErrorKind::OutOfMemory
}

enum OpenPack {
    Ok(Pack),
    Unusable,
    FdLimit,
}

fn open_pack(path: &Path) -> OpenPack {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if is_fd_limit(&e) => return OpenPack::FdLimit,
        Err(_) => return OpenPack::Unusable,
    };
    let Some(end) = file.metadata().ok().and_then(|m| m.len().checked_sub(20)) else {
        return OpenPack::Unusable;
    };
    let mut magic = [0u8; 8];
    if read_exact_at(&file, &mut magic, 0).is_none() {
        return OpenPack::Unusable;
    }
    let supported = &magic[..4] == b"PACK" && matches!(be32(&magic[4..]), 2 | 3);
    if supported && end <= OFFSET_MASK {
        OpenPack::Ok(Pack { file, end })
    } else {
        OpenPack::Unusable
    }
}

/// Resolves every `PENDING` location to a pack offset, or to `NO_LOC`. `oids` and `locs`
/// run in parallel. Opens at most `max_packs` pack descriptors; returns `None` (dropping all
/// opened packs) if descriptor limits are hit.
fn resolve(objects: &Path, oids: &[Oid], locs: &mut [u64], max_packs: usize) -> Option<Vec<Pack>> {
    let cap = max_packs.min(MAX_PACKS);
    if cap == 0 {
        for loc in locs.iter_mut() {
            if *loc == PENDING {
                *loc = NO_LOC;
            }
        }
        return Some(Vec::new());
    }
    let mut wanted: Vec<u32> = (0..u32::try_from(locs.len()).ok()?)
        .filter(|&i| locs[i as usize] == PENDING)
        .collect();
    wanted.sort_unstable_by_key(|&i| oids[i as usize]);

    // Largest index first: it holds most objects, so later lookups stay short.
    // Use `fs::metadata` so symlinked `.idx` files report the target length.
    let mut indexes: Vec<(u64, PathBuf)> = fs::read_dir(objects.join("pack"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "idx"))
        .filter_map(|e| {
            let path = e.path();
            Some((fs::metadata(&path).ok()?.len(), path))
        })
        .collect();
    indexes.sort_unstable_by(|a, b| b.cmp(a));

    let mut packs = Vec::new();
    for (_sort_len, idx_path) in indexes {
        if wanted.is_empty() || packs.len() == cap {
            break;
        }
        let idx = match File::open(&idx_path) {
            Ok(f) => f,
            Err(e) if is_fd_limit(&e) => return None,
            Err(_) => continue,
        };
        let Ok(idx_len) = idx.metadata().map(|m| m.len()) else {
            continue;
        };
        // The pack is opened at the first hit.
        let mut pack: Option<OpenPack> = None;
        let id = (packs.len() as u64) << PACK_SHIFT;
        // A failed lookup keeps the hits it reported: each one is valid by itself.
        lookup_pack(&idx, idx_len, oids, &wanted, &mut |slot, offset| {
            let state = pack.get_or_insert_with(|| open_pack(&idx_path.with_extension("pack")));
            if let OpenPack::Ok(p) = state
                && offset < p.end
            {
                locs[slot as usize] = id | offset;
            }
        });
        match pack {
            Some(OpenPack::Ok(pack)) => {
                wanted.retain(|&i| locs[i as usize] == PENDING);
                packs.push(pack);
            }
            Some(OpenPack::FdLimit) => return None,
            Some(OpenPack::Unusable) | None => {}
        }
    }
    for i in wanted {
        locs[i as usize] = NO_LOC;
    }
    Some(packs)
}

/// Stores in every resolved location an upper bound of the object's packed length: the
/// distance to the next known object of the same pack. One read of that size holds the
/// whole object.
fn bound_lengths(packs: &[Pack], locs: &mut [u64]) {
    let resolved = locs.iter().zip(0u32..).filter(|(loc, _)| **loc < PENDING);
    let mut order: Vec<(u64, u32)> = resolved.map(|(&loc, slot)| (loc, slot)).collect();
    order.sort_unstable();
    let mut pack = usize::MAX;
    // The current object, and the start of the next one.
    let (mut at, mut end) = (0, 0);
    for &(loc, slot) in order.iter().rev() {
        let (p, offset) = ((loc >> PACK_SHIFT) as usize, loc & OFFSET_MASK);
        if p != pack {
            (pack, at, end) = (p, offset, packs.get(p).map_or(offset, |pack| pack.end));
        } else if offset != at {
            (at, end) = (offset, at);
        }
        let bound = (end - at).div_ceil(BOUND_UNIT).min(BOUND_MASK);
        locs[slot as usize] = loc | bound << OFFSET_BITS;
    }
}

/// Sequential reader over one packed object.
struct Cursor<'a> {
    pack: &'a Pack,
    buf: &'a mut Vec<u8>,
    /// Bytes of `buf` already consumed.
    pos: usize,
    /// Pack offset of the byte after `buf`.
    next: u64,
    /// The object ends before this pack offset.
    limit: u64,
}

impl<'a> Cursor<'a> {
    /// Starts at pack offset `at` with a read of `first` bytes.
    fn new(
        pack: &'a Pack,
        buf: &'a mut Vec<u8>,
        at: u64,
        first: usize,
        limit: u64,
    ) -> Option<Self> {
        buf.clear();
        let mut c = Cursor {
            pack,
            buf,
            pos: 0,
            next: at,
            limit: limit.min(pack.end),
        };
        c.fill(first)?;
        Some(c)
    }

    /// Replaces the (consumed) buffer with up to `want` more bytes of the object.
    fn fill(&mut self, want: usize) -> Option<()> {
        let n = usize::try_from(self.limit.checked_sub(self.next)?)
            .unwrap_or(usize::MAX)
            .min(want);
        if n == 0 {
            return None;
        }
        self.buf.resize(n, 0);
        self.pos = 0;
        read_exact_at(&self.pack.file, self.buf, self.next)?;
        self.next += n as u64;
        Some(())
    }

    fn byte(&mut self) -> Option<u8> {
        if self.pos == self.buf.len() {
            self.fill(REFILL)?;
        }
        self.pos += 1;
        Some(self.buf[self.pos - 1])
    }

    /// Object type and inflated size.
    fn header(&mut self) -> Option<(u8, u64)> {
        object_header(|| self.byte())
    }

    /// Inflates the zlib stream at the cursor into `out`. With `whole`, the stream must end
    /// exactly when `out` is full; otherwise `out` receives a prefix of the stream.
    fn inflate(&mut self, z: &mut Decompress, out: &mut [u8], whole: bool) -> Option<()> {
        z.reset();
        let (mut read, mut written) = (0usize, 0usize);
        loop {
            if !whole && written == out.len() {
                return Some(());
            }
            if self.pos == self.buf.len() {
                // Extrapolate the rest of the stream from its ratio so far, plus a margin.
                let want = match written {
                    0 => REFILL,
                    _ => (read.saturating_mul(out.len() - written) / written)
                        .saturating_add(read / 4)
                        .saturating_add(256),
                };
                self.fill(want.min(REFILL))?;
            }
            let (before_in, before_out) = (z.total_in(), z.total_out());
            let status = z
                .decompress(
                    &self.buf[self.pos..],
                    &mut out[written..],
                    FlushDecompress::None,
                )
                .ok()?;
            let used = (z.total_in() - before_in) as usize;
            let made = (z.total_out() - before_out) as usize;
            self.pos += used;
            read += used;
            written += made;
            match status {
                Status::StreamEnd => return (written == out.len()).then_some(()),
                // No progress with input left: the stream is longer than `out`, or broken.
                _ if used == 0 && made == 0 && self.pos < self.buf.len() => return None,
                _ => {}
            }
        }
    }
}

/// Rebuilds an object of at most `cap` bytes from `base` and Git delta instructions.
fn apply_delta(base: &[u8], delta: &[u8], cap: usize, out: &mut Vec<u8>) -> Option<()> {
    let mut i = 0;
    if get_len(delta, &mut i)? != base.len() {
        return None;
    }
    let result = get_len(delta, &mut i).filter(|&n| n <= cap)?;
    out.clear();
    out.reserve(result);
    while i < delta.len() {
        let cmd = delta[i];
        i += 1;
        if cmd & 0x80 != 0 {
            let mut operand = |mask: u8, bits: u32| -> Option<usize> {
                let mut v = 0usize;
                for bit in 0..bits {
                    if cmd & (mask << bit) != 0 {
                        v |= usize::from(*delta.get(i)?) << (8 * bit);
                        i += 1;
                    }
                }
                Some(v)
            };
            let offset = operand(0x01, 4)?;
            let len = match operand(0x10, 3)? {
                0 => 0x10000,
                n => n,
            };
            out.extend_from_slice(base.get(offset..offset.checked_add(len)?)?);
        } else if cmd != 0 {
            let n = usize::from(cmd);
            out.extend_from_slice(delta.get(i..i + n)?);
            i += n;
        } else {
            return None;
        }
        if out.len() > result {
            return None;
        }
    }
    (out.len() == result).then_some(())
}

/// True if an attributes file assigns an attribute that can alter working-tree bytes
/// without changing their count. Deliberately coarse: any mention counts.
fn has_unsafe_attributes(text: &[u8]) -> bool {
    text.split(|&b| b == b'\n').any(|line| {
        // Git skips these blanks, and only these, before a comment sign.
        let blanks = line
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t' | b'\r'))
            .count();
        let line = &line[blanks..];
        // Git splits on a subset of these separators, so no attribute goes unseen.
        !line.starts_with(b"#")
            && line
                .split(|b| b.is_ascii_whitespace())
                .skip(1)
                .any(|token| {
                    let token = token
                        .strip_prefix(b"-")
                        .or_else(|| token.strip_prefix(b"!"))
                        .unwrap_or(token);
                    let name = token.split(|&b| b == b'=').next().unwrap_or_default();
                    UNSAFE_ATTRIBUTES.contains(&name)
                })
    })
}

/// Reads a small regular file and passes its text to `safe`. A missing file is safe. An
/// unreadable one is not, and neither is anything but a regular file of moderate size
/// (reading a FIFO would block).
fn file_is_safe(path: &Path, safe: impl FnOnce(&[u8]) -> bool) -> bool {
    match fs::metadata(path) {
        Ok(md) if md.is_file() && md.len() <= ATTRIBUTES_MAX as u64 => {
            fs::read(path).is_ok_and(|text| safe(&text))
        }
        Ok(_) => false,
        Err(e) => matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
}

/// Vets an attributes file on disk.
fn attributes_file_is_safe(path: &Path) -> bool {
    file_is_safe(path, |text| !has_unsafe_attributes(text))
}

/// True if a configuration file that `gix` does not read cannot name another attributes
/// file or `attr.tree`. Deliberately coarse: any mention of `attributesfile`, `include`,
/// `[attr`, or `attr.tree` counts.
fn config_is_plain(path: &Path) -> bool {
    file_is_safe(path, |text| {
        let text = text.to_ascii_lowercase();
        let mentions = |word: &[u8]| text.windows(word.len()).any(|w| w == word);
        !mentions(b"attributesfile")
            && !mentions(b"include")
            && !mentions(b"[attr")
            && !mentions(b"attr.tree")
    })
}

/// A `core.attributesFile` value as Git interpolates it, with `~/` taken from `home`. `None`
/// for the forms not resolved here: `~` without a home, `~user/`, `%(prefix)/`, and
/// `:(optional)`.
fn expand(value: &[u8], home: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(mut rest) = value.strip_prefix(b"~/") {
        // Strip repeated leading slashes so `Path::join` never discards `$HOME` on `~//...`.
        while let Some(r) = rest.strip_prefix(b"/") {
            rest = r;
        }
        let home = Path::new(home?);
        return Some(if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(OsStr::from_bytes(rest))
        });
    }
    if value.starts_with(b"~") || value.starts_with(b"%(") || value.starts_with(b":(") {
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(value)))
}

/// Calls `f` with the path `dir/name`, built on the stack unless it is long.
fn with_child<R>(dir: &Path, name: &[u8], f: impl FnOnce(&Path) -> R) -> R {
    let dir = dir.as_os_str().as_bytes();
    let mut buf = [0u8; 512];
    match buf.get_mut(..dir.len() + 1 + name.len()) {
        Some(path) => {
            let (head, tail) = path.split_at_mut(dir.len());
            head.copy_from_slice(dir);
            tail[0] = b'/';
            tail[1..].copy_from_slice(name);
            f(Path::new(OsStr::from_bytes(path)))
        }
        None => f(&Path::new(OsStr::from_bytes(dir)).join(OsStr::from_bytes(name))),
    }
}

/// The process state that decides which attribute sources Git reads outside the work tree.
///
/// [`WorktreeBlobs::discover`] uses [`Host::current`]. Tests pass another value so that the
/// Git configuration of the machine they run on cannot change their outcome.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct Host {
    /// `HOME`.
    pub home: Option<OsString>,
    /// `XDG_CONFIG_HOME`.
    pub xdg_config_home: Option<OsString>,
    /// Read the user and system Git configuration and the system attribute files. When
    /// false, only the repository's own configuration counts, and the user attributes file
    /// comes from `home` and `xdg_config_home` alone.
    pub machine_files: bool,
    /// `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`, or `GIT_ATTR_SOURCE` is set. They supply
    /// configuration or attributes that are not evaluated here, so nothing is served.
    pub env_overrides: bool,
}

impl Host {
    /// The environment of this process.
    pub fn current() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let env_overrides = var("GIT_CONFIG_PARAMETERS").is_some()
            || var("GIT_ATTR_SOURCE").is_some()
            || var("GIT_CONFIG_COUNT").is_some_and(|v| v != "0");
        Host {
            home: std::env::var_os("HOME"),
            xdg_config_home: std::env::var_os("XDG_CONFIG_HOME"),
            machine_files: true,
            env_overrides,
        }
    }

    /// No home, no machine files, and no environment overrides.
    pub fn isolated() -> Self {
        Host {
            home: None,
            xdg_config_home: None,
            machine_files: false,
            env_overrides: false,
        }
    }
}

/// Opens the repository that contains `dir`, reading the configuration sources `host`
/// allows.
fn open_repo(dir: &Path, host: &Host) -> Option<gix::Repository> {
    let options = |options: gix::open::Options, trust| {
        let mut permissions = if host.machine_files {
            gix::open::Permissions::default_for_level(trust)
        } else {
            gix::open::Permissions::isolated()
        };
        // Never shell out to a `git` binary to discover installation config.
        permissions.config.git_binary = false;
        // Git ignores an empty `XDG_CONFIG_HOME` and falls back to `$HOME/.config`. `gix`
        // does the same only when the variable is denied.
        if host.xdg_config_home.as_ref().is_some_and(|v| v.is_empty()) {
            permissions.env.xdg_config_home = gix::sec::Permission::Deny;
        }
        options.permissions(permissions)
    };
    let repo = gix::ThreadSafeRepository::discover_opts(dir, Default::default(), options).ok()?;
    Some(repo.to_thread_local())
}

/// True unless an attribute source outside the work tree is unsafe or not evaluated.
fn outside_sources_are_safe(repo: &gix::Repository, root: &Path, host: &Host) -> bool {
    let snapshot = repo.config_snapshot();
    let config = snapshot.plumbing();
    // `attr.tree` makes Git read attributes from a tree instead of the work tree and index.
    if config.string("attr.tree").is_some() {
        return false;
    }
    // `gix` reads only the `files` ref backend, so the replacement checks below see an
    // empty store on reftable (or any non-files) repositories. Bail conservatively.
    if config
        .string("extensions.refStorage")
        .is_some_and(|v| !v.eq_ignore_ascii_case(b"files"))
    {
        return false;
    }
    // `git replace` can make a checkout write another blob's bytes of equal size while the
    // index keeps the original OID. Bail whenever any `refs/replace/*` reference exists, or
    // the object store applies a replacement from another namespace
    // (`GIT_REPLACE_REF_BASE`, `gitoxide.objects.replaceRefBase`).
    if crate::repo::has_object_replacements(repo) {
        return false;
    }
    let Ok(refs) = repo.references() else {
        return false;
    };
    let Ok(mut replace) = refs.prefixed("refs/replace/") else {
        return false;
    };
    if replace.next().is_some() {
        return false;
    }
    let home = host.home.as_deref();
    let mut files = vec![repo.common_dir().join("info/attributes")];
    // Every value of every source, although Git uses only the last one.
    for value in config.strings("core.attributesFile").unwrap_or_default() {
        // Git reads nothing for an empty value.
        if value.is_empty() {
            continue;
        }
        let Some(path) = expand(&value, home) else {
            return false;
        };
        // Git resolves a relative path against its working directory: the top of the work
        // tree for most commands, the current directory for some.
        if path.is_relative() {
            files.push(root.join(&path));
        }
        files.push(path);
    }
    // The user file Git reads when `core.attributesFile` is unset. Vetted in any case.
    match host.xdg_config_home.as_deref().filter(|v| !v.is_empty()) {
        Some(xdg) => files.push(Path::new(xdg).join("git/attributes")),
        None => files.extend(home.map(|home| Path::new(home).join(".config/git/attributes"))),
    }
    if host.machine_files {
        if !INSTALLATION_CONFIG
            .iter()
            .all(|path| config_is_plain(Path::new(path)))
        {
            return false;
        }
        files.extend(SYSTEM_ATTRIBUTES.iter().map(PathBuf::from));
    }
    files.iter().all(|path| attributes_file_is_safe(path))
}

/// Per-thread decoding state for [`WorktreeBlobs::read`].
#[derive(Default)]
pub struct BlobReader {
    inflate: Option<Decompress>,
    /// Compressed pack bytes.
    input: Vec<u8>,
    key: Vec<u8>,
    scratch: Vec<u8>,
    /// Inflated deltas of the chain being resolved, outermost first, back to back.
    delta_buf: Vec<u8>,
    /// End of every delta in `delta_buf`.
    delta_ends: Vec<usize>,
    /// Every second object of a delta chain (the others go to the caller's buffer).
    base: Vec<u8>,
}

impl BlobReader {
    fn release_large_buffers(&mut self) {
        let bufs = [
            &mut self.input,
            &mut self.key,
            &mut self.scratch,
            &mut self.delta_buf,
            &mut self.base,
        ];
        for buf in bufs {
            if buf.capacity() > KEEP_CAPACITY {
                *buf = Vec::new();
            }
        }
    }

    /// Bytes held by the reader's buffers, excluding the zlib state.
    #[doc(hidden)]
    pub fn retained_bytes(&self) -> usize {
        let bufs = [
            &self.input,
            &self.key,
            &self.scratch,
            &self.delta_buf,
            &self.base,
        ];
        let ends = self.delta_ends.capacity() * size_of::<usize>();
        bufs.iter().map(|b| b.capacity()).sum::<usize>() + ends
    }
}

/// Unmodified tracked files of one scan root, readable from Git packs.
pub struct WorktreeBlobs {
    /// Scan root relative to the work tree: empty, or ending in `/`.
    prefix: Vec<u8>,
    table: Table,
    packs: Vec<Pack>,
    /// Sorted paths of the tracked `.gitattributes` files, all vetted.
    attributes: Vec<Vec<u8>>,
    nsec: bool,
    /// Owner and group of the index file.
    owner: (u32, u32),
    /// Read permission bits of the index file. Never zero.
    read_bits: u32,
    /// Device of the work tree root, as the index stores it.
    dev: u32,
    /// Largest blob that `read` returns.
    limit: u64,
    disabled: AtomicBool,
}

impl WorktreeBlobs {
    /// Prepares reads for files below `dir`. `None` when `dir` is not inside a supported
    /// work tree, or when no file could be served. Blobs larger than `limit` are never
    /// returned.
    pub fn discover(dir: &Path, limit: u64) -> Option<Self> {
        Self::discover_with_budget(dir, limit, MAX_PACKS, &Host::current())
    }

    /// [`discover`](Self::discover), opening at most `max_packs` persistent pack descriptors.
    pub fn discover_with_max_packs(dir: &Path, limit: u64, max_packs: usize) -> Option<Self> {
        Self::discover_with_budget(dir, limit, max_packs, &Host::current())
    }

    /// [`discover`](Self::discover) with the attribute sources outside the work tree taken
    /// from `host` instead of from the process environment.
    #[doc(hidden)]
    pub fn discover_with(dir: &Path, limit: u64, host: &Host) -> Option<Self> {
        Self::discover_with_budget(dir, limit, MAX_PACKS, host)
    }

    /// [`discover_with_max_packs`](Self::discover_with_max_packs) with the attribute sources
    /// outside the work tree taken from `host` instead of from the process environment.
    #[doc(hidden)]
    pub fn discover_with_budget_host(
        dir: &Path,
        limit: u64,
        max_packs: usize,
        host: &Host,
    ) -> Option<Self> {
        Self::discover_with_budget(dir, limit, max_packs, host)
    }

    /// Number of persistent pack file descriptors held by this instance.
    pub fn pack_count(&self) -> usize {
        self.packs.len()
    }

    /// True if an unsafe untracked `.gitattributes` has disabled pack reads for this root.
    pub fn is_disabled(&self) -> bool {
        self.disabled.load(Ordering::Acquire)
    }

    fn discover_with_budget(dir: &Path, limit: u64, max_packs: usize, host: &Host) -> Option<Self> {
        // An empty or relative `HOME` or relative `XDG_CONFIG_HOME` resolves against a
        // working directory that can differ between Git (work-tree top) and `gix` (CWD).
        if max_packs == 0
            || host.env_overrides
            || host
                .home
                .as_ref()
                .is_some_and(|h| h.is_empty() || !Path::new(h).is_absolute())
            || host
                .xdg_config_home
                .as_ref()
                .is_some_and(|x| !x.is_empty() && !Path::new(x).is_absolute())
        {
            return None;
        }
        let repo = open_repo(dir, host)?;
        // With reduced trust, `gix` ignores repository configuration that Git may apply.
        if repo.git_dir_trust() != gix::sec::Trust::Full
            || repo.object_hash() != gix::hash::Kind::Sha1
        {
            return None;
        }
        let root = fs::canonicalize(repo.workdir()?).ok()?;
        let dir = fs::canonicalize(dir).ok()?;
        let mut prefix = dir
            .strip_prefix(&root)
            .ok()?
            .as_os_str()
            .as_bytes()
            .to_vec();
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        if !outside_sources_are_safe(&repo, &root, host) {
            return None;
        }

        let dev = fs::metadata(&root).ok()?.dev() as u32;
        let Index {
            table,
            oids,
            attributes,
            nsec,
            owner,
            read_bits,
        } = Index::load(&repo.index_path(), &prefix, dev)?;
        // No permission class of the index file can read it: the process opened it through
        // privilege or an access control list, which proves nothing for other files.
        if read_bits == 0 {
            return None;
        }
        let objects = repo.objects.store_ref().path();

        // Tracked `.gitattributes` first: they are few, and one unsafe file ends the search.
        // Their blobs can live in packs that hold no scanned file.
        let attr_oids: Vec<Oid> = attributes.iter().map(|a| a.oid).collect();
        let mut attr_locs = vec![PENDING; attributes.len()];
        let attr_packs = resolve(objects, &attr_oids, &mut attr_locs, max_packs)?;
        bound_lengths(&attr_packs, &mut attr_locs);
        let mut blobs = WorktreeBlobs {
            prefix,
            table,
            packs: attr_packs,
            attributes: Vec::new(),
            nsec,
            owner,
            read_bits,
            dev,
            limit,
            disabled: AtomicBool::new(false),
        };
        let mut reader = BlobReader::default();
        let mut text = Vec::new();
        for (a, &loc) in attributes.iter().zip(&attr_locs) {
            let file = root.join(OsStr::from_bytes(&a.path));
            // A racily clean entry proves nothing about the file.
            let clean =
                !a.racy && fs::symlink_metadata(&file).is_ok_and(|md| blobs.matches(&a.meta, &md));
            let (size, cap) = (Some(u64::from(a.meta.size)), ATTRIBUTES_MAX);
            let blob_vetted = loc != NO_LOC
                && blobs
                    .object(&mut reader, loc, size, cap, usize::MAX, &mut text)
                    .is_some();
            if blob_vetted && has_unsafe_attributes(&text) {
                return None;
            }
            // A clean file equals the index version, so one read vets both.
            if !(blob_vetted && clean) && !attributes_file_is_safe(&file) {
                return None;
            }
            // Neither the index version nor a file known to equal it could be read.
            if !blob_vetted && !clean {
                return None;
            }
        }
        blobs.attributes = attributes.into_iter().map(|a| a.path).collect();
        blobs.attributes.sort_unstable();

        // Untracked `.gitattributes` in the scan root and the directories above it. The
        // walk reports the directories below.
        let mut above = root.clone();
        let mut rel = Vec::new();
        for part in dir.strip_prefix(&root).ok()?.components() {
            if !blobs.directory_is_safe(&above, [&rel, b"", b""]) {
                return None;
            }
            above.push(part);
            rel.extend_from_slice(part.as_os_str().as_bytes());
            rel.push(b'/');
        }
        if !blobs.directory_is_safe(&above, [&rel, b"", b""]) {
            return None;
        }

        // Release attribute pack descriptors before opening data pack descriptors so
        // peak open pack FDs never exceed `max_packs`.
        blobs.packs.clear();
        blobs.packs = resolve(objects, &oids, &mut blobs.table.loc, max_packs)?;
        drop(oids);
        bound_lengths(&blobs.packs, &mut blobs.table.loc);
        if !blobs.table.loc.iter().any(|&loc| loc != NO_LOC) {
            return None;
        }
        Some(blobs)
    }

    /// True unless `dir` holds an untracked `.gitattributes` with unsafe attributes. The
    /// concatenated `rel` is `dir` relative to the work tree: empty, or ending in `/`.
    fn directory_is_safe(&self, dir: &Path, rel: [&[u8]; 3]) -> bool {
        let key = || rel.iter().flat_map(|part| part.iter()).chain(ATTRIBUTES);
        let tracked = self
            .attributes
            .binary_search_by(|path| path.iter().cmp(key()))
            .is_ok();
        tracked || with_child(dir, ATTRIBUTES, attributes_file_is_safe)
    }

    /// Must be called for every directory of the walk before its files are read. `rel` is
    /// `dir` relative to the scan root. An untracked `.gitattributes` with unsafe attributes
    /// disables all further reads.
    pub fn enter_dir(&self, dir: &Path, rel: &Path) {
        if self.disabled.load(Ordering::Acquire) {
            return;
        }
        let rel = rel.as_os_str().as_bytes();
        let slash: &[u8] = if rel.is_empty() { b"" } else { b"/" };
        if !self.directory_is_safe(dir, [&self.prefix, rel, slash]) {
            self.disabled.store(true, Ordering::Release);
        }
    }

    /// Whether `lstat` data proves the file unchanged since Git recorded `m`, and readable
    /// by this process.
    fn matches(&self, m: &Meta, md: &Metadata) -> bool {
        md.file_type().is_file()
            && md.size() == u64::from(m.size)
            && md.mtime() as u32 == m.mtime.0
            && md.ctime() as u32 == m.ctime.0
            && (!self.nsec
                || (md.mtime_nsec() as u32 == m.mtime.1 && md.ctime_nsec() as u32 == m.ctime.1))
            && md.ino() as u32 == m.ino
            && md.dev() as u32 == self.dev
            // The owner and group of the index file select the same permission class as for
            // the index file, which this process could read.
            && (md.uid(), md.gid()) == self.owner
            && md.mode() & self.read_bits == self.read_bits
    }

    /// Reads the file at `rel` (relative to the scan root) from a pack if `md`, its `lstat`
    /// data, proves it unmodified. `out` receives the first `max` bytes of the content.
    /// Returns the full content length.
    pub fn read(
        &self,
        reader: &mut BlobReader,
        rel: &Path,
        md: &Metadata,
        max: usize,
        out: &mut Vec<u8>,
    ) -> Option<u64> {
        if self.disabled.load(Ordering::Acquire) {
            return None;
        }
        let mut key = std::mem::take(&mut reader.key);
        key.clear();
        key.extend_from_slice(&self.prefix);
        key.extend_from_slice(rel.as_os_str().as_bytes());
        let found = self.table.find(&key, &mut reader.scratch);
        reader.key = key;
        let found = found?;
        let (m, loc) = (self.table.meta.get(found)?, *self.table.loc.get(found)?);
        if loc == NO_LOC || u64::from(m.size) > self.limit || !self.matches(m, md) {
            return None;
        }
        let size = u64::from(m.size);
        let cap = usize::try_from(self.limit).unwrap_or(usize::MAX);
        let done = self.object(reader, loc, Some(size), cap, max, out);
        reader.release_large_buffers();
        done.map(|()| size)
    }

    /// Materializes the blob at `loc` into `out`, truncated to `max` bytes. The blob must
    /// not be larger than `cap`, and with `expect`, it must have exactly that size.
    fn object(
        &self,
        reader: &mut BlobReader,
        loc: u64,
        expect: Option<u64>,
        cap: usize,
        max: usize,
        out: &mut Vec<u8>,
    ) -> Option<()> {
        const BLOB: u8 = 3;
        const OFS_DELTA: u8 = 6;
        let pack = self.packs.get((loc >> PACK_SHIFT) as usize)?;
        let BlobReader {
            inflate,
            input,
            delta_buf,
            delta_ends,
            base,
            ..
        } = reader;
        let z = inflate.get_or_insert_with(Decompress::new);
        delta_buf.clear();
        delta_ends.clear();

        // Walk the delta chain down to its base object, keeping every inflated delta.
        let mut at = loc & OFFSET_MASK;
        // Size of the object that the innermost delta read so far applies to.
        let mut base_size = 0;
        // The first read and the end of the object: exact for the outermost object.
        let (mut first, mut limit) = match (loc >> OFFSET_BITS) & BOUND_MASK {
            BOUND_MASK => (REFILL, u64::MAX),
            bound => ((bound * BOUND_UNIT) as usize, at + bound * BOUND_UNIT),
        };
        let (mut from, mut to) = loop {
            let chain = delta_ends.len();
            let mut cur = Cursor::new(pack, input, at, first, limit)?;
            let (kind, size) = cur.header()?;
            let len = usize::try_from(size).ok()?;
            match kind {
                BLOB if chain == 0 => {
                    if len > cap || expect.is_some_and(|e| e != size) {
                        return None;
                    }
                    let keep = len.min(max);
                    out.resize(keep, 0);
                    return cur.inflate(z, out, keep == len);
                }
                BLOB if len == base_size => {
                    // The objects of the chain alternate between two buffers. The last
                    // one must land in `out`.
                    let (from, to) = if chain.is_multiple_of(2) {
                        (out, base)
                    } else {
                        (base, out)
                    };
                    from.resize(len, 0);
                    cur.inflate(z, from, true)?;
                    break (from, to);
                }
                OFS_DELTA if chain < MAX_DELTA_DEPTH => {
                    let start = delta_buf.len();
                    if len > DELTA_MAX || start + len > CHAIN_MAX {
                        return None;
                    }
                    let distance = offset_varint(|| cur.byte())?;
                    delta_buf.resize(start + len, 0);
                    cur.inflate(z, &mut delta_buf[start..], true)?;
                    delta_ends.push(start + len);
                    let delta = &delta_buf[start..];
                    let mut i = 0;
                    let source = get_len(delta, &mut i).filter(|&n| n <= DELTA_MAX)?;
                    let result = get_len(delta, &mut i)?;
                    // The outermost delta yields the blob; every other one yields the base
                    // of the delta read before it. Reject a mismatch before reading more.
                    let fits = if chain == 0 {
                        result <= cap.min(DELTA_MAX) && expect.is_none_or(|e| e == result as u64)
                    } else {
                        result == base_size
                    };
                    if !fits {
                        return None;
                    }
                    base_size = source;
                    // The base ends before this object. Its packed length is unknown: most
                    // bases pack to less than 5/8 of their size.
                    limit = at;
                    at = at.checked_sub(distance).filter(|_| distance > 0)?;
                    first = (base_size / 8 * 5 + 512).min(REFILL);
                }
                // `REF_DELTA` (thin-pack leftovers), other object types, a base of the wrong
                // size, and over-long chains.
                _ => return None,
            }
        };
        for i in (0..delta_ends.len()).rev() {
            let start = i.checked_sub(1).map_or(0, |j| delta_ends[j]);
            apply_delta(from, &delta_buf[start..delta_ends[i]], DELTA_MAX, to)?;
            std::mem::swap(&mut from, &mut to);
        }
        from.truncate(max);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(mtime: Stamp, ctime: Stamp) -> Meta {
        Meta {
            size: 0,
            mtime,
            ctime,
            ino: 0,
        }
    }

    #[test]
    fn table_finds_every_path_and_nothing_else() {
        let paths: Vec<Vec<u8>> = (0..100u32)
            .map(|i| format!("dir{}/file{:03}.rs", i / 37, i).into_bytes())
            .collect();
        let mut sorted = paths.clone();
        sorted.sort();
        let mut table = Table::default();
        let mut prev = Vec::new();
        for (i, p) in sorted.iter().enumerate() {
            table
                .push(&prev, p, meta((0, 0), (0, 0)), i as u64)
                .unwrap();
            prev.clone_from(p);
        }
        let mut scratch = Vec::new();
        for (i, p) in sorted.iter().enumerate() {
            assert_eq!(table.find(p, &mut scratch), Some(i));
        }
        for miss in ["", "dir0", "dir0/file000.r", "dir0/file000.rs2", "zzz", "a"] {
            assert_eq!(table.find(miss.as_bytes(), &mut scratch), None, "{miss}");
        }
        assert_eq!(Table::default().find(b"x", &mut scratch), None);
    }

    #[test]
    fn delta_copies_and_inserts() {
        let base = b"hello world";
        // Sizes 11 -> 13, copy 6 bytes from offset 0, insert "there", copy 2 from offset 9.
        let delta = [11, 13, 0x90, 6, 5, b't', b'h', b'e', b'r', b'e', 0x91, 9, 2];
        let mut out = Vec::new();
        apply_delta(base, &delta, 13, &mut out).unwrap();
        assert_eq!(out, b"hello thereld");
        // Result over the cap, wrong base size, out-of-range copy, reserved opcode, and
        // short result.
        assert!(apply_delta(base, &delta, 12, &mut out).is_none());
        assert!(apply_delta(b"hello", &delta, 99, &mut out).is_none());
        assert!(apply_delta(base, &[11, 4, 0x91, 9, 4], 99, &mut out).is_none());
        assert!(apply_delta(base, &[11, 1, 0], 99, &mut out).is_none());
        assert!(apply_delta(base, &[11, 9, 0x90, 6], 99, &mut out).is_none());
    }

    #[test]
    fn offset_varint_matches_git_encoding() {
        let decode = |bytes: &[u8]| {
            let mut it = bytes.iter().copied();
            offset_varint(|| it.next())
        };
        assert_eq!(decode(&[0x05]), Some(5));
        assert_eq!(decode(&[0x80, 0x00]), Some(128));
        assert_eq!(decode(&[0x81, 0x7f]), Some(383));
        assert_eq!(decode(&[0x80]), None);
    }

    #[test]
    fn varints_reject_bits_beyond_64() {
        let mut at = 0;
        assert_eq!(get_len(&[0x96, 0x01], &mut at), Some(150));
        // 9 × 7 bits, then bit 63.
        let top = [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01];
        assert_eq!(get_len(&top, &mut 0), Some(1 << 63));
        // Bit 64 and above.
        let over = [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02];
        assert_eq!(get_len(&over, &mut 0), None);
        assert_eq!(get_len(&[0x80; 12], &mut 0), None);

        let header = |bytes: &[u8]| {
            let mut it = bytes.iter().copied();
            object_header(|| it.next())
        };
        // Type 3 (blob), size 0x5 | 0x12 << 4.
        assert_eq!(header(&[0xb5, 0x12]), Some((3, 0x125)));
        // 4 + 8 × 7 = 60 bits, then 4 more fit, a fifth does not.
        let ones = |last: u8| [&[0xbf][..], &[0xff; 8], &[last]].concat();
        assert_eq!(header(&ones(0x0f)), Some((3, u64::MAX)));
        assert_eq!(header(&ones(0x1f)), None);
        assert_eq!(header(&[0xbf; 20]), None);
    }

    #[test]
    fn racy_entries_compare_mtime_and_ctime() {
        let stamp = (100, 500);
        assert!(!racy(&meta((99, 0), (99, 999)), stamp, true));
        assert!(racy(&meta((100, 500), (99, 0)), stamp, true));
        // Old mtime (backdated), ctime as late as the index.
        assert!(racy(&meta((50, 0), (100, 500)), stamp, true));
        assert!(!racy(&meta((50, 0), (100, 499)), stamp, true));
        // Whole seconds: a ctime in the index's second is racy whatever the nanoseconds.
        assert!(racy(&meta((50, 0), (100, 0)), stamp, false));
        assert!(!racy(&meta((50, 0), (99, 999)), stamp, false));
    }

    #[test]
    fn unsafe_attributes_are_detected() {
        for text in [
            "*.bin filter=lfs diff=lfs merge=lfs -text\n",
            "*.c ident\n",
            "*.txt working-tree-encoding=UTF-16\n",
            "[attr]mine filter=x\n",
            "\"a b\" -filter\n",
            "  *.x\ttext\tident  \n",
            "*.x filter\r\n",
            // Git does not skip these before `#`: the line is a pattern with attributes.
            "\x0c# *.x filter\n",
            "\x0b# *.x ident\n",
        ] {
            assert!(has_unsafe_attributes(text.as_bytes()), "{text:?}");
        }
        for text in [
            "",
            "# *.bin filter=lfs\n",
            " \t\r# *.bin filter=lfs\n",
            "* text=auto eol=lf\n*.png binary\n",
            "filter.txt text\nident -diff\n",
            "*.rs linguist-generated=true diff=rust\n",
        ] {
            assert!(!has_unsafe_attributes(text.as_bytes()), "{text:?}");
        }
    }

    #[test]
    fn attribute_file_paths_expand_like_git() {
        let home = Some(OsStr::new("/home/u"));
        let expand = |v: &str, home| expand(v.as_bytes(), home);
        assert_eq!(expand("~/a", home), Some(PathBuf::from("/home/u/a")));
        assert_eq!(expand("~/a", None), None);
        assert_eq!(expand("/etc/a", None), Some(PathBuf::from("/etc/a")));
        assert_eq!(expand("rel/a", None), Some(PathBuf::from("rel/a")));
        for unresolved in ["~", "~user/a", "%(prefix)/a", ":(optional)/a"] {
            assert_eq!(expand(unresolved, home), None, "{unresolved}");
        }
    }

    #[test]
    fn child_paths_are_joined_on_and_off_the_stack() {
        with_child(Path::new("/a/b"), b"c", |p| {
            assert_eq!(p, Path::new("/a/b/c"))
        });
        let long = format!("/{}", "x".repeat(600));
        with_child(Path::new(&long), b"c", |p| {
            assert_eq!(p, Path::new(&long).join("c"));
        });
    }

    #[test]
    fn released_reader_keeps_no_large_buffer() {
        let mut reader = BlobReader {
            input: Vec::with_capacity(REFILL),
            delta_buf: Vec::with_capacity(CHAIN_MAX),
            base: Vec::with_capacity(DELTA_MAX),
            key: Vec::with_capacity(KEEP_CAPACITY + 1),
            scratch: Vec::with_capacity(16),
            delta_ends: Vec::with_capacity(MAX_DELTA_DEPTH),
            inflate: None,
        };
        reader.release_large_buffers();
        for buf in [&reader.input, &reader.delta_buf, &reader.base, &reader.key] {
            assert!(buf.capacity() <= KEEP_CAPACITY);
        }
        assert_eq!(reader.input.capacity(), REFILL);
        assert!(reader.retained_bytes() <= 2 * KEEP_CAPACITY);
    }

    /// A version 2 pack index with one object at a large offset in slot `large`, and no
    /// large offset table.
    fn one_object_idx(offset: u32) -> (tempfile::NamedTempFile, Oid) {
        let mut oid = [0u8; 20];
        oid[0] = 0x10;
        let mut idx = vec![0xff, b't', b'O', b'c', 0, 0, 0, 2];
        for b in 0..256 {
            idx.extend_from_slice(&u32::from(b >= 0x10).to_be_bytes());
        }
        idx.extend_from_slice(&oid);
        idx.extend_from_slice(&[0; 4]);
        idx.extend_from_slice(&offset.to_be_bytes());
        idx.extend_from_slice(&[0xee; 40]);
        let mut file = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut file, &idx).unwrap();
        (file, oid)
    }

    #[test]
    fn large_offsets_stay_inside_their_table() {
        let lookup = |offset| {
            let (file, oid) = one_object_idx(offset);
            let len = file.as_file().metadata().unwrap().len();
            let mut hits = Vec::new();
            let done = lookup_pack(file.as_file(), len, &[oid], &[0], &mut |slot, at| {
                hits.push((slot, at));
            });
            (done, hits)
        };
        assert_eq!(lookup(64), (Some(()), vec![(0, 64)]));
        // Large offset 0 would read the checksums after the (empty) table.
        assert_eq!(lookup(0x8000_0000), (None, vec![]));
    }
}
