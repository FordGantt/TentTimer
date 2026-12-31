pub use tt_updates::files::*;
#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};
    use std::{fs, path::Path};
    use uuid::Uuid;

    #[test]
    fn ordinary_paths_and_unsafe_names() {
        for name in [
            r"\\server\share\foo",
            r"\\?\D:\Temp",
            r"..\relative",
            r"C:relative",
            r"C:\a\..\b",
            r"C:\a\.\b",
            r"C:\foo:bar",
            r"C:\aux.txt",
            r"C:\test \files",
            r"C:\prn",
            r"C:\COM².any",
        ] {
            assert!(check_local(Path::new(name)).is_err(), "{name}");
        }
        assert!(check_local(Path::new(r"C:\应用 文件\TentTimer")).is_ok());
    }

    #[test]
    fn handles_pin_names_and_rollback_only_our_files() -> Result<()> {
        let scratch = crate::test_area().join(format!("tt-setup-{}", Uuid::new_v4().simple()));
        let root = scratch.join("模拟 安装");
        let dir = Directory::create(&root)?;
        ensure!(dir.empty()? && dir.free_bytes()? > 0);
        dir.writable()?;
        let mut changes = Changes::default();
        changes.replace(&dir, "TT.bin", None, Some(b"first"))?;
        changes.commit(&mut vec![]);
        assert_eq!(dir.read("TT.bin", 100)?, b"first");
        changes.replace(&dir, "TT.bin", dir.file("TT.bin", true)?, Some(b"second"))?;
        assert!(fs::write(root.join("TT.bin"), b"third").is_err());
        assert!(fs::rename(&root, scratch.join("move")).is_err());
        changes.rollback()?;
        assert_eq!(dir.read("TT.bin", 100)?, b"first");
        assert!(
            changes
                .replace(&dir, "TT.bin", None, Some(b"third"))
                .is_err()
        );
        changes.rollback()?;
        assert_eq!(dir.read("TT.bin", 100)?, b"first");
        changes.replace(&dir, "TT.bin", dir.file("TT.bin", true)?, None)?;
        changes.commit(&mut vec![]);
        ensure!(dir.empty()?);
        drop(dir);
        assert!(!scratch.try_exists()?);
        Ok(())
    }

    #[test]
    #[ignore = "requires permission to create an NTFS hard link in the test directory"]
    fn refuse_hard_links() -> Result<()> {
        let root = crate::test_area().join(format!("tt-hard-{}", Uuid::new_v4().simple()));
        let dir = Directory::create(&root)?;
        dir.create_new("TT.bin", b"sample")?;
        let alias = root.join("alias.bin");
        fs::hard_link(root.join("TT.bin"), &alias)?;
        assert_eq!(build_reference_hash(&alias, 64)?, digest(b"sample"));
        assert!(dir.file("TT.bin", false).is_err());
        assert!(dir.file("TT.bin", true).is_err());
        fs::remove_file(alias)?;
        dir.file("TT.bin", true)?.unwrap().delete()?;
        Ok(())
    }
}
