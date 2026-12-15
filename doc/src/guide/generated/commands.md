| Command | Description | Examples |
|---|---|---|
| `:q` | Quit. This is blocked if there is unsaved track edits.  |  |
| `:q!` | Quit and discard unsaved track changes. |  |
| `:w [path]` | Save the editted BED track in focus to a local path. | `:w ./peaks.bed` |
| `:wq [path]` | Write the focused track as with `:w`, then quit if no changes remain unsaved. |  |
| `:ws [name-or-path]` | Save the session by name or path. Omit the argument to update the active session. | `:ws brca`, `:ws ./brca.toml` |
| `:wsq [name-or-path]` | Save the session as with `:ws`, then quit if no track changes remain unsaved. | `:wsq brca` |
| `:new` | Create an untitled BED track below the focused track and focus it. |  |
| `:open <path>…`, `:e` | Open one or more files as tracks. Quote paths that contain spaces. | `:e reads.bam 'my peaks.bed'` |
| `:ls` | Open the contig list. |  |
| `:change-reference <reference>` | Close all tracks and load a new reference. Save track changes first. | `:change-reference hg19` |
| `:change-reference! <reference>` | Close all tracks, discard unsaved changes, and load a new reference. |  |
| `:paired` | Show read pairs in all alignment tracks and clear their sorting and filters. Case-insensitive. |  |
| `:clear` | Restore the default display for all alignment tracks. Case-insensitive. |  |
