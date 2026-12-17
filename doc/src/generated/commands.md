| Command | Description | Examples |
|---|---|---|
| `:q` | Quit. Blocked if there is unsaved track edits. |  |
| `:ls` | Open the contig list. |  |
| `:open <path>…`, `:e` | Open one or more files as tracks. Quote paths that contain spaces. | `:e reads.bam 'my peaks.bed'` |
| `:change-reference <reference>` | Close all tracks and load a new reference. Save track changes first. | `:change-reference hg19` |
| `:q!` | Quit and discard unsaved track edites. |  |
| `:change-reference! <reference>` | Close all tracks, discard unsaved changes, and load a new reference. |  |
| `:paired` | Show read pairs in all alignment tracks and clear their sorting and filters. Case-insensitive. |  |
| `:clear` | Restore the default display for all alignment tracks. Case-insensitive. |  |
| `:w [path]` | Save the editted BED track in focus. If a local path is not provided, overwrite the original BED file. | `:w`, `:w ./peaks.bed` |
| `:wq [path]` | Save the editted BED track in focus and quit. If a local path is not provided, overwrite the original BED file. | `:wq`, `:wq ./peaks.bed` |
| `:ws [name-or-path]` | Save the session by name or path. Omit the argument to update the active session. | `:ws brca`, `:ws ./brca.toml` |
| `:new` | Create an untitled BED track below the focused track and focus it. |  |
