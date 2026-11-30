//! Who may open a served path, and how. The C library checks every open
//! against the path's mode, owner and group, as it would a file's; this sets
//! them. It has no QNX calls, so it is tested on any host.

use std::io;

/// The mode, owner and group a path is served with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    mode: u32,
    uid: u32,
    gid: u32,
}

impl Access {
    /// Owned by root: readable by everyone, and writable by root alone when
    /// `writable` (0644, else 0444). What a path gets unless told otherwise.
    pub fn default_for(writable: bool) -> Access {
        Access { mode: if writable { 0o644 } else { 0o444 }, uid: 0, gid: 0 }
    }

    /// The permission bits, as `chmod` takes them (0o664: owner and group
    /// read and write, others read). Anything above 0o777 is refused.
    pub fn mode(mode: u32) -> io::Result<Access> {
        if mode & !0o777 != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("mode {mode:o}: only the permission bits 0777")));
        }
        Ok(Access { mode, uid: 0, gid: 0 })
    }

    /// The same mode, owned by `uid` and group `gid`.
    pub fn owned_by(self, uid: u32, gid: u32) -> Access {
        Access { uid, gid, ..self }
    }

    pub fn permissions(&self) -> u32 {
        self.mode
    }
    pub fn uid(&self) -> u32 {
        self.uid
    }
    pub fn gid(&self) -> u32 {
        self.gid
    }

    /// Refuses a mode that grants writing to a resource that refuses every
    /// write: the path would say yes, and every write would then fail.
    pub fn check_for(&self, writable: bool) -> io::Result<()> {
        if !writable && self.mode & 0o222 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("mode {:o} grants writing, but the resource takes no writes", self.mode),
            ));
        }
        Ok(())
    }

    /// Parses `<octal mode>[:<uid>:<gid>]`, as a driver's command line takes it.
    pub fn parse(s: &str) -> io::Result<Access> {
        let bad = || io::Error::new(io::ErrorKind::InvalidInput, format!("{s}: expected <octal mode>[:<uid>:<gid>]"));
        let mut parts = s.split(':');
        let mode = parts.next().and_then(|m| u32::from_str_radix(m, 8).ok()).ok_or_else(bad)?;
        let access = Access::mode(mode)?;
        match (parts.next(), parts.next(), parts.next()) {
            (None, None, None) => Ok(access),
            (Some(u), Some(g), None) => {
                let (uid, gid) = (u.parse().map_err(|_| bad())?, g.parse().map_err(|_| bad())?);
                Ok(access.owned_by(uid, gid))
            }
            _ => Err(bad()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_writable() {
        assert_eq!(Access::default_for(true).permissions(), 0o644);
        assert_eq!(Access::default_for(false).permissions(), 0o444);
        assert_eq!((Access::default_for(true).uid(), Access::default_for(true).gid()), (0, 0));
    }

    #[test]
    fn mode_takes_only_permission_bits() {
        assert!(Access::mode(0o664).is_ok());
        assert!(Access::mode(0o4755).is_err());
        assert!(Access::mode(0o1000).is_err());
    }

    #[test]
    fn a_write_mode_needs_a_writable_resource() {
        assert!(Access::mode(0o664).unwrap().check_for(false).is_err());
        assert!(Access::mode(0o444).unwrap().check_for(false).is_ok());
        assert!(Access::mode(0o664).unwrap().check_for(true).is_ok());
    }

    #[test]
    fn parses_mode_and_owner() {
        assert_eq!(Access::parse("664").unwrap(), Access::mode(0o664).unwrap());
        assert_eq!(Access::parse("0660:0:100").unwrap(), Access::mode(0o660).unwrap().owned_by(0, 100));
        for bad in ["", "9", "664:1", "664:a:1", "664:1:2:3", "7777"] {
            assert!(Access::parse(bad).is_err(), "{bad} parsed");
        }
    }
}
