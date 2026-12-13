use super::{Repository, committed_spec, validate_commit_id};
use crate::{
    CancelToken, Error, GitPath, ImageSource, Result,
    image::{IMAGE_TOO_LARGE, MAX_IMAGE_BYTES, check_image_size, read_image_bytes},
    process::{GitOutput, checked, git_command, run, run_network},
};
use std::time::Duration;

/// One picture of a preview is not worth the long wait a pull request itself gets.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);

impl Repository {
    /// The bytes of one side of an image comparison, bounded by the 10 MiB image limit.
    /// A `File` source is not a repository operation; use `read_image_file` for it.
    pub fn image_bytes(&self, source: &ImageSource, cancel: &CancelToken) -> Result<Vec<u8>> {
        match source {
            ImageSource::Blob { id } => self.blob_bytes(id, cancel),
            ImageSource::Worktree { path } => self.worktree_bytes(path, cancel),
            ImageSource::Committed { commit, path } => self.committed_bytes(commit, path, cancel),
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
        image_output(run(command, MAX_IMAGE_BYTES, cancel))
    }

    /// An image a pull request leaves unchanged is not in its private copy yet, so Git downloads
    /// it here, from the repository of the pull request, within a time limit.
    fn committed_bytes(
        &self,
        commit: &str,
        path: &GitPath,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>> {
        let spec = committed_spec(commit, path)?;
        let output = if self.copy.is_some() {
            let mut command = self.network_command();
            command.args(["cat-file", "blob"]).arg(spec);
            run_network(command, MAX_IMAGE_BYTES, cancel, DOWNLOAD_TIMEOUT).and_then(|output| {
                if output.timed_out {
                    return Err(Error::Document("Downloading the image timed out".into()));
                }
                Ok(output)
            })
        } else {
            let mut command = git_command(&self.root);
            command.args(["cat-file", "blob"]).arg(spec);
            run(command, MAX_IMAGE_BYTES, cancel)
        };
        image_output(output)
    }

    fn worktree_bytes(&self, path: &GitPath, cancel: &CancelToken) -> Result<Vec<u8>> {
        let relative = path.relative_path()?;
        self.validate_path(path)?;
        read_image_bytes(&self.root.join(relative), false, cancel)
    }
}

fn image_output(output: Result<GitOutput>) -> Result<Vec<u8>> {
    match output {
        Err(Error::OutputLimit) => Err(Error::Document(IMAGE_TOO_LARGE.into())),
        output => check_image_size(checked(output?)?),
    }
}
