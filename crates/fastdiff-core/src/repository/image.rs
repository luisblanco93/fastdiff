use super::{Repository, validate_commit_id};
use crate::{
    CancelToken, Error, GitPath, ImageSource, Result,
    image::{IMAGE_TOO_LARGE, MAX_IMAGE_BYTES, check_image_size, read_image_bytes},
    process::{checked, git_command, run},
};

impl Repository {
    /// The bytes of one side of an image comparison, bounded by the 10 MiB image limit.
    /// A `File` source is not a repository operation; use `read_image_file` for it.
    pub fn image_bytes(&self, source: &ImageSource, cancel: &CancelToken) -> Result<Vec<u8>> {
        match source {
            ImageSource::Blob { id } => self.blob_bytes(id, cancel),
            ImageSource::Worktree { path } => self.worktree_bytes(path, cancel),
            ImageSource::File { .. } => Err(Error::InvalidData(
                "a file image is not a repository object".into(),
            )),
        }
    }

    fn blob_bytes(&self, id: &str, cancel: &CancelToken) -> Result<Vec<u8>> {
        // IDs cross the helper boundary: only full object IDs, never revision syntax.
        validate_commit_id(id).map_err(|_| Error::InvalidData("invalid image object ID".into()))?;
        let mut command = git_command(&self.root);
        command.args(["cat-file", "blob", id]);
        match run(command, MAX_IMAGE_BYTES, cancel) {
            Err(Error::OutputLimit) => Err(Error::Document(IMAGE_TOO_LARGE.into())),
            output => check_image_size(checked(output?)?),
        }
    }

    fn worktree_bytes(&self, path: &GitPath, cancel: &CancelToken) -> Result<Vec<u8>> {
        let relative = path.relative_path()?;
        self.validate_path(path)?;
        read_image_bytes(&self.root.join(relative), false, cancel)
    }
}
