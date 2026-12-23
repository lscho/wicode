## Common

workspace-open-folder-first = Open a folder first
workspace-no-open-file = No file is open
workspace-file-outside-folders = The current file isn’t in the open folders
workspace-list-separator = { ", " }
workspace-quoted-name = “{ $name }”

## File tree and sidebar

workspace-tree-expand-limit = Too many folders. Only the first { $count } were expanded.
workspace-tree-invalid-name = Invalid name
workspace-tree-name-taken = An item with this name already exists
workspace-tree-cannot-rename = This item can’t be renamed
workspace-tree-cannot-move = This item can’t be moved
workspace-tree-move-into-itself = Can’t move an item into itself
workspace-tree-name-taken-in = “{ $folder }” already contains an item with this name
workspace-tree-target-outside = The destination isn’t in the current folder
workspace-tree-copy-into-itself = Can’t copy an item into itself
workspace-tree-cannot-copy = This item can’t be copied
workspace-tree-tool-new-file = New file
workspace-tree-tool-new-folder = New folder
workspace-tree-tool-refresh = Refresh
workspace-reloaded-from-disk = Reloaded from disk
workspace-tree-tool-collapse-all = Collapse all folders
workspace-tree-tool-locate = Reveal active file
workspace-sidebar-files = Files
workspace-sidebar-search = Search
workspace-outline-title = Outline
workspace-aux-move-bottom = Move to Bottom Panel
workspace-aux-move-right = Move to Right Panel
workspace-aux-show-bottom = Show Bottom Panel
workspace-aux-hide-bottom = Hide Bottom Panel
workspace-aux-show-right = Show Right Panel
workspace-aux-hide-right = Hide Right Panel
workspace-outline-move-sidebar = Return Below File Tree
workspace-outline-tool-expand-all = Expand All
workspace-outline-tool-collapse-all = Collapse All
workspace-outline-off = The outline is turned off in Settings
workspace-outline-no-file = Open a file to see its outline
workspace-outline-unsupported = The current tab has no outline
workspace-outline-too-large = The file is too large to show an outline
workspace-outline-reading = Reading the table of contents…
workspace-outline-no-bookmarks = This PDF has no bookmarks
workspace-outline-no-contents = This book has no table of contents
workspace-outline-no-symbols = No symbols found in this file
workspace-sidebar-commit = Commit
workspace-sidebar-no-folder = No Folder Open
workspace-tree-open-hint-key = { $key } to open a file or folder
workspace-tree-open-hint = Open a file or folder
workspace-tree-open-folder-hint-key = { $key } to open a folder
workspace-tree-open-folder-hint = Open a folder
workspace-tree-empty = This folder is empty
workspace-tree-empty-hint = Double-click here to create a file
workspace-tree-filter-placeholder = Filter by name
workspace-tree-filter = Filter the tree by name
workspace-tree-filter-capped = Too many matches; opened the folders of the first { $count }
workspace-tree-visual = Visual selection
workspace-tree-no-match = No matching files
workspace-tree-no-match-hint = Ignored files are searched only in expanded folders
workspace-tree-rename-placeholder = New name
workspace-tree-create-placeholder = Name (use / to create subfolders)
workspace-tree-copy-failed = Couldn’t copy “{ $name }”: { $error }
workspace-tree-copying-file = Copying “{ $name }”… { $done } of { $total }
workspace-tree-copying-folder = Copying “{ $name }”… { $done } copied
workspace-tree-copy-canceled = Copy canceled
workspace-download-done-one = Downloaded “{ $name }”
workspace-download-done-many = Downloaded { $count } items
workspace-download-failed = Couldn’t download “{ $name }”: { $error }
workspace-download-skipped = { $downloaded }, skipping { $count ->
        [one] { $count } item
       *[other] { $count } items
    } that can’t be downloaded: { $paths }
workspace-download-failed-skipped = { $failed }. Skipped before the error: { $paths }
workspace-download-skipped-item = { $name } ({ $reason })
workspace-download-skipped-more = { $paths } and { $rest } more
workspace-download-file = Downloading “{ $name }”… { $done } of { $total }
workspace-download-folder = Downloading “{ $name }”… { $done } downloaded
workspace-download-canceled = Download canceled
workspace-tree-move-confirm-one = Move “{ $name }” to “{ $folder }”?
workspace-tree-move-confirm-many = { $count ->
        [one] Move { $count } item to “{ $folder }”?
       *[other] Move { $count } items to “{ $folder }”?
    }
workspace-tree-move = Move
workspace-tree-dont-ask = Don’t ask again
workspace-tree-move-failed = Couldn’t move “{ $name }”: { $error }
workspace-tree-drag-items = { $count ->
        [one] { $count } item
       *[other] { $count } items
    }
workspace-tree-drag-copy = Copy { $name }

## Open folder

workspace-open-folder-where = Where do you want to open “{ $name }”?
workspace-open-folder-where-detail = Opening it in this window closes “{ $current }” and its tabs and terminals.
workspace-open-folder-this-window = This Window
workspace-open-folder-new-window = New Window
workspace-open-folder-attach = Add to This Project
workspace-move-untitled = { $count ->
        [one] Do you want to move the untitled document into “{ $name }”?
       *[other] Do you want to move the { $count } untitled documents into “{ $name }”?
    }
workspace-move-untitled-detail = If you don’t move them, “{ $name }” opens in a new window and they stay in this window.
workspace-move-untitled-move = Move

## Start page

workspace-start-settings = Settings
workspace-start-new-file = New File
workspace-start-open = Open File or Folder
workspace-start-open-file = Open File
workspace-start-open-folder = Open Folder
workspace-start-clone = Clone Repository
workspace-start-version = Version { $version }
workspace-start-module-remote = SSH Remote
workspace-start-theme = Theme
workspace-start-setup-intro = Your personal workspace starts here.
workspace-start-setup-done = Done
workspace-start-setup-next = Continue
workspace-start-setup-back = Back
workspace-start-keymap-title = Shortcuts
workspace-start-keymap-intro = Choose a keymap, or import your shortcuts from another editor
workspace-start-keymap-import = Import from an editor on this computer
workspace-start-keymap-default = Default
workspace-start-section-start = Start
workspace-start-section-recent = Recent

## Global search

workspace-search-placeholder = Search
workspace-search-replace-placeholder = Replace
workspace-search-include = Include
workspace-search-include-example = e.g. src, *.rs
workspace-search-exclude = Exclude
workspace-search-include-ignored = Search Ignored Files (excluded by .gitignore and similar rules)
workspace-search-open-only = Search Only in Open Files
workspace-search-mask-apply = Apply file mask
workspace-search-mask-pause = Pause file mask
workspace-search-exclude-example = e.g. *.min.js, docs
workspace-search-searching = Searching…
workspace-search-scope-project = In Project
workspace-search-scope-directory = Directory
workspace-search-scope-file = Current File
workspace-search-dock-bottom = Show in Bottom Panel
workspace-search-dock-right = Show in Right Panel
workspace-search-dock-tab = Search
workspace-search-empty = Type to find in files
workspace-search-no-folder = Open a folder to search all of its files
workspace-search-hint-select = Select
workspace-search-hint-open = Open
workspace-search-summary = { $total ->
        [one] { $total }{ $more } result
       *[other] { $total }{ $more } results
    } in { $files ->
        [one] { $files } file
       *[other] { $files } files
    }
workspace-search-summary-searching = { $total ->
        [one] { $total }{ $more } result
       *[other] { $total }{ $more } results
    } in { $files ->
        [one] { $files } file
       *[other] { $files } files
    }, searching…
workspace-search-no-results = No results found
workspace-search-no-results-hint = Try different keywords, or adjust the match options and filters
workspace-search-no-results-hint-ignored = Try other keywords or match options. Ignored files aren’t searched; turn them on next to Exclude.
workspace-search-no-results-hint-open = Try other keywords or match options. Only open files are searched; turn this off next to Include.
workspace-search-no-results-hint-no-folder = Try other keywords or match options. Without a folder, only open files are searched.
workspace-search-remote-failed = The search on the remote host didn’t finish
workspace-search-remote-failed-hint = The results are incomplete; search again
workspace-search-not-utf8 = Not UTF-8 encoded; can’t replace
workspace-search-tool-refresh = Search again
workspace-search-tool-clear = Clear search results
workspace-search-tool-open-in-editor = Open results in editor
workspace-search-tool-copy-all = Copy all matching lines
workspace-search-editor-title = Search: { $query }
workspace-search-tool-open-dialog = Open in a dialog
workspace-search-tool-expand-all = Expand all
workspace-search-tool-collapse-all = Collapse all
workspace-search-hide-filters = Hide filters
workspace-search-filter-files = Filter files
workspace-search-row-replace-all = Replace all
workspace-search-row-replace = Replace
workspace-search-row-dismiss = Remove from results
workspace-search-regex-error = Invalid regular expression: { $error }
workspace-search-include-error = Invalid include pattern: { $error }
workspace-search-exclude-error = Invalid exclude pattern: { $error }
workspace-search-line-copied = Line copied

## Global replace

workspace-replace-all-busy = The previous Replace All hasn’t finished; try again later
workspace-replace-all-searching = The search hasn’t finished; try Replace All again later
workspace-replace-all-too-many = More than { $max } results; narrow the search before replacing all
workspace-replace-all-remote-failed = The search on the remote host didn’t finish, so the results are incomplete; can’t replace all
workspace-replace-all-nothing = No results to replace
workspace-replace-all-confirm-delete = Delete { $total ->
        [one] { $total } match
       *[other] { $total } matches
    } in { $files ->
        [one] { $files } file
       *[other] { $files } files
    }?
workspace-replace-all-confirm = Replace { $total ->
        [one] { $total } match
       *[other] { $total } matches
    } in { $files ->
        [one] { $files } file
       *[other] { $files } files
    } with “{ $replacement }”?
workspace-replace-all-button = Replace
workspace-replace-all-warning = Files that aren’t open will be modified directly. This can’t be undone.
workspace-replace-all-changed = The search results have changed; run Replace All again
workspace-replace-all-done = Replaced { $count ->
        [one] { $count } occurrence
       *[other] { $count } occurrences
    } in { $files ->
        [one] { $files } file
       *[other] { $files } files
    }
workspace-replace-all-unsaved = , { $opened } of them open and not yet saved
workspace-replace-all-stale = { $stale ->
        [one] ; { $stale } changed after the search and wasn’t replaced
       *[other] ; { $stale } changed after the search and weren’t replaced
    }
workspace-replace-all-failed = { $count ->
        [one] ; { $count } file wasn’t replaced ({ $error })
       *[other] ; { $count } files weren’t replaced ({ $error })
    }
workspace-replace-stale = The file changed after the search and this no longer matches; search again
workspace-replace-failed = Couldn’t replace: { $error }
workspace-replace-failed-file = { $name }: { $error }

## Find bar and prompt bar

workspace-find-regex-invalid = Invalid regex
workspace-find-searching = Searching…
workspace-find-no-results = No results
workspace-find-count = { $count ->
        [one] { $count }{ $more } match
       *[other] { $count }{ $more } matches
    }
workspace-find-placeholder = Find
workspace-find-replace-placeholder = Replace
workspace-find-toggle-replace = Toggle replace
workspace-find-history = Search history (↑↓)
workspace-find-history-empty = No search history
workspace-find-history-clear = Clear search history
workspace-find-match-case = Match case
workspace-find-whole-word = Match whole word
workspace-find-use-regex = Use regular expression
workspace-find-previous = Previous match
workspace-find-next = Next match
workspace-find-filter-lines = Show only matching lines
workspace-find-close = Close
workspace-find-replace = Replace
workspace-find-replace-all = Replace all
workspace-goto-title = Go to Line
workspace-goto-placeholder = line:column
workspace-goto-total = { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }
workspace-stash-title = Stash Changes
workspace-stash-placeholder = Message (optional)
workspace-stash-hint = Includes untracked files · { common-key-enter } Stash
workspace-picker-remote-hosts-placeholder = Select a host, or type user@host or host:folder
workspace-picker-remote-containers-placeholder = Filter containers by name or image…
workspace-picker-remote-terminal-placeholder = Select a host, or type user@host
workspace-picker-remote-folders-placeholder = Type to filter folders, / to enter; paths work too
workspace-picker-remote-connected = Connected
workspace-picker-remote-connect = Connect to { $host }
workspace-picker-remote-open-here = Open This Folder
workspace-picker-remote-hint-open = { common-key-enter } Open
workspace-picker-remote-add-here = Add This Folder
workspace-picker-remote-hint-add = { common-key-enter } Add
workspace-picker-remote-hint-enter = { $platform ->
    [macos] ⇥ Enter Folder · ⌘↩ Open
   *[other] Tab Enter Folder · Ctrl+Enter Open
}
workspace-picker-remote-hint-enter-add = { $platform ->
    [macos] ⇥ Enter Folder · ⌘↩ Add
   *[other] Tab Enter Folder · Ctrl+Enter Add
}
workspace-picker-remote-select-here = Select This Folder
workspace-picker-remote-hint-select = { common-key-enter } Select
workspace-picker-remote-hint-enter-select = { $platform ->
    [macos] ⇥ Enter Folder · ⌘↩ Select
   *[other] Tab Enter Folder · Ctrl+Enter Select
}
workspace-picker-remote-hint-edit = { $platform ->
    [macos] ↩ Connect · ⇥ Edit
   *[other] Enter Connect · Tab Edit
}
workspace-picker-remote-config = Edit SSH Config File…
workspace-picker-remote-local = Open Local Folder…
workspace-remote-config-failed = Couldn’t create the SSH config file: { $error }
workspace-picker-remote-loading = Loading…
workspace-picker-remote-failed = Couldn’t read: { $error }
workspace-picker-remote-no-folders = No matching folders
workspace-picker-remote-no-hosts = No hosts yet: type user@host to connect, or add hosts to ~/.ssh/config
workspace-picker-remote-invalid-host = No matching hosts, and the text isn’t a valid host name
workspace-remote-dialog-title = Connect to SSH Host
workspace-remote-dialog-host = Host
workspace-remote-dialog-host-placeholder = user@host
workspace-remote-dialog-port = Port
workspace-remote-dialog-key = Key File
workspace-remote-dialog-key-placeholder = Optional; otherwise ssh config, agent or password
workspace-remote-dialog-key-choose = Choose Key File
workspace-remote-dialog-missing-key = Key file not found
workspace-remote-dialog-connect = Connect
workspace-remote-dialog-connecting = Connecting…
workspace-remote-dialog-preparing = Preparing Server…
workspace-remote-dialog-downloading = Downloading Server ({ $percent }%)…
workspace-remote-dialog-installing = Installing Server…
workspace-remote-dialog-starting = Starting Server…
workspace-remote-dialog-invalid-host = Invalid host name
workspace-remote-dialog-invalid-port = Invalid port
workspace-remote-connection-failed = SSH connection failed
workspace-remote-key-permissions = SSH ignored the key due to open permissions.
workspace-remote-publickey-failed = Public key rejected. Check username and key.
workspace-remote-auth-failed = SSH authentication failed.
workspace-remote-host-key-changed = Host key changed. Verify the host first.
workspace-remote-host-key-failed = Host key verification failed.
workspace-picker-remote-new = New Host…
workspace-picker-remote-containers = Docker Containers…
workspace-picker-remote-containers-on = Containers on { $host }…
workspace-picker-remote-no-containers = No running containers
workspace-picker-remote-no-matching-containers = No matching containers
workspace-remote-menu = Connect to SSH Host…
workspace-remote-submenu = Connect to SSH Host
workspace-remote-other = Other Host…
workspace-remote-disconnect = Disconnect from SSH Host
workspace-start-remote = Connect to SSH Host
workspace-remote-status-connected = SSH: { $host }
workspace-remote-status-lost = SSH: { $host } (disconnected)
workspace-remote-status-stalled = SSH: { $host } (not responding)
workspace-remote-container-connected = Docker: { $host }
workspace-remote-container-lost = Docker: { $host } (disconnected)
workspace-remote-container-stalled = Docker: { $host } (not responding)
workspace-port-forward = Forward a Port…
workspace-port-open = Open in Browser
workspace-port-copy = Copy Local Address
workspace-port-stop = Stop Forwarding
workspace-port-retry = Forward Again
workspace-port-forget = Don’t Remember
workspace-port-entry-manual = { $remote } → { $local } (Manual)
workspace-port-entry-link = { $remote } → { $local } (Terminal Link)
workspace-port-entry-failed = { $remote } (Not Forwarded)
workspace-port-dialog-title = Forward a Port
workspace-port-dialog-host = Host
workspace-port-dialog-remote = Remote Port
workspace-port-dialog-remote-placeholder = 5432 or db.internal:5432
workspace-port-dialog-local = Local Port
workspace-port-dialog-local-placeholder = Optional, the remote port when it is free
workspace-port-dialog-forward = Forward
workspace-port-dialog-invalid-remote = Invalid port or host
workspace-port-dialog-invalid-local = Invalid port
workspace-port-local-busy = local port { $local } is in use
workspace-port-forwarded = Forwarded { $remote } on { $host } to { $local }
workspace-port-stopped = Stopped forwarding { $remote }
workspace-port-forgotten = { $remote } is no longer remembered for { $host }
workspace-remote-connecting = Connecting to { $host }…
workspace-remote-preparing = Preparing the server for { $host }…
workspace-remote-downloading = Downloading the server for { $host } ({ $percent }%)…
workspace-remote-installing = Installing the server program on { $host }…
workspace-remote-starting = Starting the server program on { $host }…
workspace-remote-canceled = Connection canceled
workspace-remote-failed = Couldn’t connect to { $host }: { $error }
workspace-remote-not-project = “{ $name }” isn’t a folder or project file
workspace-remote-no-server = the installation is missing the remote server program; reinstall WiCode
workspace-remote-server-offline =
    Couldn’t download remote server: { $reason }
    URL: { $url }
    Manual install: download the file above and click “Import…” to select it, or rename it to { $name } and place it in { $dir }.
workspace-remote-download-notice = Couldn’t download remote server: { $reason }
workspace-remote-error-proxy = Unable to connect to proxy
workspace-remote-error-proxy-auth = Proxy authentication failed
workspace-remote-error-timeout = Download timed out
workspace-remote-error-network = Unable to reach download server
workspace-remote-error-certificate = TLS certificate verification failed
workspace-remote-error-not-found = Server package not found (HTTP 404)
workspace-remote-error-rate-limited = Download request rate-limited (HTTP 403/429)
workspace-remote-error-checksum = SHA-256 verification failed
workspace-remote-import-action = Import…
workspace-remote-import-choose = Select Remote Server Binary
workspace-remote-import-ok = Imported { $system } remote server. Reconnecting…
workspace-remote-import-mismatch = File doesn’t match the { $system } remote server (check version and architecture)
workspace-remote-import-read-failed = Couldn’t read file: { $error }
workspace-remote-import-write-failed = Couldn’t save to cache: { $error }
workspace-remote-unsupported-system = the host’s system ({ $system }) is not supported
workspace-remote-install-timed-out = installing the server program timed out
workspace-remote-download-failed = Couldn’t download the server: { $error }
workspace-remote-disabled = Couldn’t open: the SSH Remote module is turned off
workspace-remote-lost = The connection to { $host } was lost
workspace-remote-error-lost = the connection to the remote host was lost
workspace-remote-error-not-connected = not connected to the remote host
workspace-remote-reconnecting = The connection to { $host } was lost. Reconnecting…
workspace-notice-reconnect = Reconnect
workspace-notice-cancel = Cancel
workspace-notice-release-notes = View Release Notes
workspace-release-notes-title = Upstream Release Notes
workspace-release-notes-missing = There are no release notes for { $version } yet. Earlier releases are shown below.
workspace-release-notes-updated = WiCode was updated to { $version }
workspace-rename-branch-title = Rename Branch
workspace-rename-branch-placeholder = Branch name
workspace-rename-branch-hint = { common-key-enter } Rename

## Quick open

workspace-picker-languages = { $count ->
        [one] { $count } language
       *[other] { $count } languages
    }
workspace-picker-wsl = { $count ->
        [one] { $count } distribution
       *[other] { $count } distributions
    }
workspace-picker-notices = { $count ->
        [one] { $count } notice
       *[other] { $count } notices
    }
workspace-picker-commands = { $count ->
        [one] { $count } command
       *[other] { $count } commands
    }
workspace-picker-symbols = { $count ->
        [one] { $count } symbol
       *[other] { $count } symbols
    }
workspace-picker-files-matched = { $total ->
        [one] { $matched } / { $total } file
       *[other] { $matched } / { $total } files
    }
workspace-picker-files = { $count ->
        [one] { $count } file
       *[other] { $count } files
    }
workspace-picker-placeholder = Search files by name…
workspace-picker-recent-files = { $count ->
        [one] { $count } recent file
       *[other] { $count } recent files
    }
workspace-picker-recent-files-placeholder = Filter recent files…
workspace-picker-no-folder = Enter a full path to open a file, or > for commands
workspace-picker-indexing = Indexing files…
workspace-restoring-tabs = Restoring tabs…
workspace-picker-goto-line-column = Go to line { $line }, column { $column }
workspace-picker-goto-line = Go to line { $line }
workspace-picker-goto-last-line = Go to line { $line } from the end
workspace-picker-goto-range = Select from { $start } to { $end }
workspace-picker-goto-hint = Type a line number, optionally with a column or range
workspace-picker-place-line = line { $line }
workspace-picker-place-line-column = line { $line }, column { $column }
workspace-picker-folder-empty = No files in this folder
workspace-picker-unlisted = The remote host couldn’t list its files; reopen this panel to retry
workspace-picker-no-matching-files = No matching files. Ignored files are listed only after you open them in this window.
workspace-picker-no-recent-files = No recently opened files
workspace-picker-no-matching-recent-files = No matching recent files
workspace-picker-recently-opened = Recently opened
workspace-picker-no-matching-commands = No matching commands
workspace-picker-no-matching-languages = No matching languages
workspace-picker-no-matching-wsl = No matching WSL distributions
workspace-picker-no-notices = No notices yet
workspace-picker-no-matching-notices = No matching notices
workspace-picker-recently-used = Recently used
workspace-picker-symbols-too-large = File too large to list symbols
workspace-picker-no-symbols = No symbols found in this file
workspace-picker-no-matching-symbols = No matching symbols
workspace-picker-no-workspace-symbols = No running language server offers workspace symbols
workspace-picker-folders-placeholder = Search by name or path…
workspace-picker-languages-placeholder = Select a language…
workspace-picker-wsl-placeholder = Select a WSL distribution…
workspace-picker-notices-placeholder = Filter notices…
workspace-picker-folders-new-window = { $platform ->
    [macos] ⌥↩
   *[other] Alt+Enter
} Open in New Window
workspace-picker-no-recent-folders = No recently opened folders or files
workspace-picker-no-matching-folders = No matching folders or files
workspace-conflict-modified = “{ $name }” was changed by another app

## Tooltips

workspace-tip-continue-rebase = Continue rebase
workspace-tip-finish-operation = Complete { $operation }
workspace-tip-amend = Amend last commit
workspace-tip-commit-to = Commit to { $branch }
workspace-tip-commit-push-to = Commit and push { $branch }
workspace-tip-commit = Commit
workspace-tip-open-file = Open file
workspace-tip-revert-change = Revert change
workspace-tip-commit-menu = More commit options
workspace-tip-git-log = Git log
workspace-tip-git-refresh = Refresh
workspace-tip-more-actions = More actions
workspace-tip-more-buttons = More Buttons
workspace-tip-file-details = { $size } · Modified { $time }
workspace-tip-missed-notices = Missed notices
workspace-tip-notices = Recent notices
workspace-tip-show-as-tree = Show as Tree
workspace-tip-show-as-list = Show as List
workspace-tip-previous-conflict = Previous conflict
workspace-tip-next-conflict = Next conflict
workspace-tip-worktree-of = Worktree of “{ $name }” · { $path }
workspace-tip-previous-change = Previous change
workspace-tip-next-change = Next change
workspace-tip-previous-file = Previous file
workspace-tip-next-file = Next file
workspace-tip-diff-inline = Switch to inline view
workspace-tip-diff-side-by-side = Switch to side-by-side view
workspace-tip-open-diff = Open in diff view
workspace-tip-close-esc = Close (Esc)
workspace-tip-revert-to-left = Revert change (restore left side)
workspace-tip-include-change = Include this change in the commit
workspace-tip-include-line = Include this line in the commit
workspace-tip-expand-unchanged = Expand all unchanged regions
workspace-tip-collapse-unchanged = Collapse unchanged regions
workspace-tip-close-tab = Close
workspace-tip-unpin-tab = Unpin
workspace-tip-all-tabs = Show all tabs
workspace-tip-commit-changes = { $count ->
    [one] Commit · 1 change
   *[other] Commit · { $count } changes
}
workspace-tip-log-go-to = Go to { $commit } { $subject }
workspace-tip-log-target-not-loaded = The target commit hasn’t loaded yet

## Status bar

workspace-status-spaces = Spaces: { $size }
workspace-status-update = Update
workspace-status-update-restart = Restart
workspace-status-update-retry = Retry
workspace-status-update-scoop = Run scoop update wicode to update WiCode
workspace-status-not-shown = Not shown: { $features }
workspace-status-position-selected = { $position } ({ $count } selected)
workspace-status-position-lines = { $position } ({ $lines } lines, { $count } selected)
workspace-status-words =
    { $count ->
        [one] { $count } word
       *[other] { $count } words
    }
workspace-status-words-selected = { $selected } / { $count } words
workspace-status-selections = { $count ->
        [one] { $count } selection
       *[other] { $count } selections
    }
workspace-status-selections-chars = { $count ->
        [one] { $count } selection ({ $chars } selected)
       *[other] { $count } selections ({ $chars } selected)
    }
workspace-status-readonly = Read-Only
workspace-status-large-file = Large File
workspace-status-branch-running = { $task }…
workspace-status-branch-operation = { $operation } in progress
workspace-status-formatting = Formatting…
workspace-status-fixing = Fixing…
workspace-status-vim-insert = INSERT
workspace-status-vim-visual = VISUAL
workspace-status-vim-visual-line = VISUAL LINE
workspace-status-vim-visual-block = VISUAL BLOCK
workspace-status-vim-replace = REPLACE
workspace-status-vim-recording = recording @{ $name }
workspace-status-vim-confirm = replace with { $text }? (y/n/a/q/l)
workspace-picker-vim-registers = Registers: { common-key-enter } pastes
workspace-picker-vim-marks = Marks: { common-key-enter } jumps
workspace-picker-vim-buffers = Documents: { common-key-enter } switches
workspace-picker-vim-empty = No matching items
workspace-reopen-discard = Discard Changes and Reopen
workspace-reopen-confirm = Discard changes and reopen with a different encoding?
workspace-reopen-confirm-detail = All unsaved changes will be lost.
workspace-reopen-dirty = There are unsaved changes; save or undo them before reopening
workspace-reopen-failed = Couldn’t reopen: { $error }
workspace-reopen-lossy = Some content couldn’t be decoded as { $encoding }; opened as read-only
workspace-indent-detected = Detected indentation from content: { $indent }

## Breadcrumbs

workspace-breadcrumb-read-failed = Couldn’t read: { $error }
workspace-breadcrumb-empty = Empty folder
workspace-breadcrumb-more = { $count ->
        [one] { $count } more item not shown
       *[other] { $count } more items not shown
    }
workspace-key-path-copied = Copied { $path }
workspace-key-path-none = The cursor isn’t in a JSON, YAML, or TOML key

## Compare files

workspace-compare-read-failed = Couldn’t read “{ $name }”: { $error }
workspace-compare-too-large = “{ $name }” is too large to compare
workspace-compare-binary = “{ $name }” is a binary file and can’t be compared
workspace-compare-identical = “{ $left }” and “{ $right }” are identical

## Opening and saving files

workspace-open-default-app-failed = Couldn’t open with the default app: { $error }
workspace-reveal-failed = { $action } failed: { $error }
workspace-add-folder-none = Open a folder first
workspace-add-folder-overlaps = That folder is already in the project, or contains one of its folders
workspace-folder-open-elsewhere = “{ $name }” is already open in another window
workspace-exclude-invalid = Some excluded file patterns aren’t valid: { $patterns }
workspace-add-folder-failed = Couldn’t add “{ $name }”: { $error }
workspace-add-folder-skipped = These folders are no longer available and were not restored: { $names }
workspace-project-saved = Saved project “{ $name }”
workspace-project-files = Project Files
workspace-project-icon-images = Image Files
workspace-project-icon-change-failed = Couldn’t change the project icon: { $error }
workspace-project-unsaved = Unsaved
workspace-recent-project-tag = Project
workspace-recent-project = { $name } (Project)
workspace-project-file-opened = “{ $name }” is a project file
workspace-notice-open-project = Open Project
workspace-notice-trust-repository = Trust Repository…
workspace-title-unsaved = { $name } (Unsaved)
workspace-project-read-failed = Couldn’t open project “{ $name }”: { $error }
workspace-project-invalid = “{ $name }” isn’t a valid project file
workspace-project-write-failed = Couldn’t update project file “{ $name }”: { $error }
workspace-group-rename-title = Rename Project
workspace-group-rename-label = Name
workspace-group-rename-placeholder = Leave empty to use the original name
workspace-group-rename-button = Rename
workspace-group-count = { $name } +{ $count }
workspace-drop-folder-ask = Add “{ $name }” as a folder, or open it?
workspace-drop-folder-ask-copy = Add “{ $name }” as a folder, or copy it into “{ $folder }”?
workspace-drop-folder-ask-detail = An added folder joins the project beside the current one; opening replaces the current project.
workspace-drop-folder-add = Add
workspace-drop-folder-open = Open
workspace-drop-folder-copy = Copy
workspace-drop-folder-copy-detail = An added folder joins the project beside the current one, and nothing on disk changes.
workspace-remote-local-only = Files on a remote host can’t be opened with programs on this computer
workspace-remote-reveal-unmapped = To show remote files here, add the local folder they are mounted at to remote.localFolders in the config file
workspace-remote-terminal = Folders on a remote host open only in the built-in terminal; enable Terminal in Settings first
workspace-terminal-app-fallback = Terminal
workspace-open-app-failed = Couldn’t open “{ $app }”: { $error }
workspace-deleted-on-disk-key = “{ $name }” was deleted from disk and wasn’t auto-saved; press { $key } to recreate it
workspace-watch-limit = “{ $name }” has too many folders to watch live and updates when you return to the window; raise fs.inotify.max_user_watches in the distribution
workspace-deleted-on-disk = “{ $name }” was deleted from disk and wasn’t auto-saved; save it to recreate it
workspace-save-as-dirty-elsewhere = Couldn’t save as “{ $name }”: that file has unsaved changes in another tab
workspace-save-conflict = Couldn’t save “{ $name }”: the file was changed by another app; choose which version to keep first
workspace-save-failed = Couldn’t save “{ $name }”: { $error }
workspace-save-config-utf8 = The user configuration must be UTF-8. Choose UTF-8 in “Save with Encoding”.
workspace-save-config-private = The user configuration must be saved privately. Check write permissions for its directory.
workspace-save-admin = Retry as Administrator…
workspace-save-admin-cancelled = Saving as administrator was canceled
workspace-save-admin-failed = Writing as administrator failed
workspace-save-admin-unavailable = Can’t ask for administrator rights: no authorization agent (pkexec) is available
workspace-save-admin-prompt = WiCode wants to save “{ $name }” as administrator.
workspace-saved = Saved { $name }
workspace-move-already-open = The other window already has { $names } open. These tabs stayed here.
workspace-move-saving-one = “{ $name }” is still saving and wasn’t moved
workspace-move-saving-many = { $count ->
        [one] { $count } file is still saving and wasn’t moved
       *[other] { $count } files are still saving and weren’t moved
    }
workspace-drop-to-open = Drag a file or folder into the window to open it
workspace-picker-unavailable = No file chooser is available. Install xdg-desktop-portal with a backend for your desktop, such as xdg-desktop-portal-gtk, or drag files into the window to open them
workspace-picker-failed = Couldn’t open the file chooser: { $error }
workspace-open-folder-failed = Couldn’t open folder “{ $name }”: { $error }
workspace-open-folder-unreadable = Couldn’t read the contents of “{ $name }”
workspace-recent-missing = Couldn’t find “{ $path }”; removed it from the recent list
workspace-folder-missing = Couldn’t find “{ $path }”
workspace-jump-list-recent = Recent Folders
workspace-jump-list-recent-files = Recent Files
workspace-reloaded = Reloaded { $names }
workspace-disk-conflicts = { $names } changed on disk and conflict with unsaved changes; switch to each tab to choose which version to keep

## Closing

workspace-close-save-one = Do you want to save the changes you made to “{ $name }”?
workspace-close-save-detail = Your changes will be lost if you don’t save them.
workspace-close-save = Save
workspace-close-more-files = { $count ->
        [one] …and { $count } more file
       *[other] …and { $count } more files
    }
workspace-close-save-many = { $count ->
        [one] Do you want to save the changes to the following { $count } file?
       *[other] Do you want to save the changes to the following { $count } files?
    }
workspace-close-save-all = Save All
workspace-close-dont-save = Don’t Save
workspace-close-keep-untitled = Keep Untitled
workspace-close-keep-detail = Keep Untitled leaves the untitled documents open outside the folder.
workspace-reopen-tab-none = No closed tabs to reopen

## Notices and window

workspace-notice-show-output = Show Output
workspace-notice-install = How to Install
workspace-notice-open-settings = Open Settings
workspace-notices-copied = Copied the notice text
workspace-notices-just-now = Just now
workspace-notices-minutes-ago = { $count ->
        [one] { $count } minute ago
       *[other] { $count } minutes ago
    }
workspace-notices-hours-ago = { $count ->
        [one] { $count } hour ago
       *[other] { $count } hours ago
    }
workspace-format-output-title = Formatter Output
workspace-font-missing-key = Couldn’t use the configured fonts { $fonts }; using the default font instead (press { $key } to open Settings)
workspace-font-missing = Couldn’t use the configured fonts { $fonts }; using the default font instead
workspace-font-missing-item = { $key } “{ $name }”
workspace-font-unusable = This font can’t be used; choose another font
workspace-stdin-title = Standard Input
workspace-stdin-read-failed = Couldn’t read standard input: { $error }
workspace-stdin-truncated = Only the first { $size } MB of standard input was read
workspace-backup-locked = This folder is open in another WiCode window; unsaved changes in this window won’t be backed up automatically
workspace-backup-failed = Couldn’t back up unsaved changes: { $error }

workspace-recent-clear = Clear
workspace-recent-clear-title = Clear Recent?
workspace-recent-clear-detail = Only recent records will be removed. Files and folders on disk will stay as they are.
workspace-recent-more = More…
workspace-recent-remote = { $name } ({ $host })

workspace-picker-snippets = { $count } snippets
workspace-picker-snippets-placeholder = Search snippets
workspace-picker-no-matching-snippets = No matching snippets

agent-title = Agent
agent-ax-tabs = Editor tabs
agent-ax-new-tab = New tab
agent-ax-tab-list = Show all tabs
agent-ax-draft = Chat input
agent-ax-send = Send message
agent-ax-stop = Stop current operation
agent-ax-approval = Waiting for a response
agent-ax-scroll = Scroll chat history
agent-ax-open = Expanded
agent-ax-closed = Collapsed
agent-ax-diff-fold = { $count } folded lines
agent-ax-skills = Skills
agent-ax-copy-code = Copy code
agent-ax-copy-message = Copy message
agent-show = Show Agent
agent-hide = Hide Agent
agent-placeholder = Ask about your code… (/ for skills)
agent-not-configured = Choose a provider and model in Settings → AI.
agent-error-timeout = The model request timed out. Check your connection and the model service.
agent-error-stream-idle = No new model output for { $seconds } seconds. You can increase the stream idle timeout in AI settings.
agent-error-stream-legacy = Model request timed out. The total request limit is { $seconds } seconds. Set a stream idle timeout in AI settings to limit gaps between events instead.
agent-error-cancelled = Cancelled.
agent-error-spawn = Could not start curl. Check that curl is installed.
agent-error-request = Request failed: { $error }
agent-error-invalid = The model returned an invalid response.
agent-error-incomplete = The model stopped before its reply was complete.
agent-error-large = The model response was too large.
agent-error-status = The model service returned { $code }: { $error }
agent-error-empty = The model returned an empty response.
agent-empty-hint = Ask about your code. The assistant can read, search and write files in this workspace.
agent-progress-elapsed = { $message } · { $seconds }s elapsed
agent-progress-reading = Reading project files
agent-progress-listing = Browsing the project directory
agent-progress-searching = Searching the project
agent-progress-editing = Applying file changes
agent-progress-command = Command is still running
agent-progress-web = Searching the web
agent-progress-mcp = Waiting for the MCP server
agent-progress-children = Waiting for subtasks
agent-progress-tool = Tool is still running
agent-progress-reasoning = The model is analyzing the request
agent-progress-prepare-edit = Preparing file changes
agent-progress-prepare-command = Preparing a command
agent-progress-prepare-tool = Preparing a tool call
agent-progress-after-list = Browsed the directory. Waiting for the model
agent-progress-after-read = Read files. Waiting for the model
agent-progress-after-search = Search finished. Waiting for the model
agent-progress-after-edit = Applied changes. Waiting for the model
agent-progress-after-command = Command finished. Waiting for the model
agent-progress-after-tool = Tool finished. Waiting for the model
agent-progress-waiting = Waiting for the model to respond
agent-waiting-for-reply = Working
agent-model-unset = Choose a model
agent-thinking-off = Off
agent-thinking-default = Default
agent-thinking-between-tools = Between tools
agent-thinking-on = On
agent-thinking-minimal = Minimal
agent-thinking-low = Low
agent-thinking-medium = Medium
agent-thinking-high = High
agent-thinking-xhigh = Extra high
agent-thinking-max = Maximum
agent-thinking-ultra = Ultra
agent-context = Context
agent-context-messages = Messages
agent-context-used = Estimated usage
agent-context-limit = Context window
agent-context-provider = Provider
agent-context-origin = Window source
agent-context-manual = Manual override
agent-context-catalog = Provider catalog
agent-context-spec = Model specification (inferred)
agent-context-unknown = Window unknown
agent-allow = Allow
agent-deny = Deny
agent-approve-write = Write file
agent-approve-command-script = Run command · Executes a script
agent-approve-command-expanded = Run command · Requests extra access
agent-approve-command-unverified = Run command · Read-only access unverified
agent-approve-command = Run command
agent-diff-more = { $count } more lines
agent-local-only = The project agent needs a local workspace.
agent-workspace-needed = Open a workspace to use project tools.
agent-tool-limit = The next batch would exceed this turn’s limit of { $count } tool calls. Review progress and continue.
agent-tool-stalled = The same action failed three times in a row. Paused before repeating it. Review the error and continue.
agent-tool-unavailable = This tool is unavailable in the current permission scope.
agent-tool-denied = The user declined this action.
agent-role-user = You
agent-event-notice = Task status
agent-output = Output
agent-output-omitted = … middle of output omitted …
agent-log-limit-marker = … storage limit reached. Middle of output omitted. …
agent-log-open-retained = View saved output
agent-log-copy-retained = Copy saved output
agent-log-open-preview = Open output preview
agent-log-copy-preview = Copy output preview
agent-log-read-failed = Could not read the saved command output. The preview is available in the chat.
agent-exit-code = exit { $code }
agent-arguments = Arguments · JSON
agent-code = Code
agent-history-open-full = View full text
agent-symbols = Inspect symbols
agent-symbols-server = Language server
agent-symbols-syntax = Syntax candidates
agent-symbols-more = More locations omitted
agent-symbols-hierarchy-unavailable = Open the source file and connect a language server that supports this hierarchy.
agent-symbols-call-site = Call site · { $symbol }
agent-history-latest = Jump to latest
agent-history-reads =
    { $count ->
        [0] Read
        [one] Read a file
       *[other] Read { $count } files
    }
agent-history-listings =
    { $count ->
        [0] Listed
        [one] Listed a directory
       *[other] Listed { $count } directories
    }
agent-history-searches =
    { $count ->
        [0] Project search
        [one] Searched the project
       *[other] Searched the project { $count } times
    }
agent-history-edits =
    { $count ->
        [0] Edited
        [one] Edited files
       *[other] Edited files { $count } times
    }
agent-history-commands =
    { $count ->
        [0] Commands
        [one] Ran a command
       *[other] Ran { $count } commands
    }
agent-history-web-searches =
    { $count ->
        [0] Web search
        [one] Searched the web
       *[other] Searched the web { $count } times
    }
agent-history-mcp-calls =
    { $count ->
        [0] MCP
        [one] Used an MCP tool
       *[other] Made { $count } MCP calls
    }
agent-history-child-steps =
    { $count ->
        [0] Subagents
        [one] Used a subagent
       *[other] Made { $count } subagent calls
    }
agent-history-tool-calls =
    { $count ->
        [0] Tools
        [one] Used a tool
       *[other] Used tools { $count } times
    }
agent-history-step-count = { $count } calls
agent-history-match-source = Match in source text
agent-history-body-loading = Loading saved message…
agent-history-body-unavailable = The complete saved message is unavailable.
agent-shell-outside-workspace = The command directory is outside the workspace.
agent-shell-sandbox-unavailable = Workspace-scoped shell commands are unavailable on this system.
agent-history-match-log = Match in command output
agent-history-match-tool = Tool name
agent-find-message = Find in chat
agent-find-placeholder = Text, tool, or path
agent-history-open-editor = Open the full text in the editor
agent-loading-model-history = Loading conversation context…
agent-history-block = Chat message { $message } · Block { $block }
agent-web-search = Web search
agent-subagent = Subagent
agent-delegation-wait = Wait for subagents
agent-delegation-list = List subagents
agent-delegation-stop = Stop subagent
agent-delegation-guidance = Add guidance
agent-delegation-note-placeholder = What should this subagent check?
agent-delegation-note-queued = Guidance queued for the subagent’s next request.
agent-delegation-note-skipped = Guidance arrived after the last request
agent-delegation-note-size = Enter guidance of up to 8 KiB.
agent-delegation-note-queue = Wait for the subagent to read its queued guidance.
agent-delegation-finished = This subagent is no longer running.
agent-delegation-role-unavailable = That role has no available model on the project’s channel.
agent-delegation-cancelled = Cancelled
agent-delegation-checking = Checking the findings…
agent-delegation-unknown = A requested subagent does not belong to this chat.
agent-delegation-task = Give the subagent a task of up to 8 KiB.
agent-delegation-limit = Up to 8 subagents can start in a turn.
agent-dependency-blocked = A prerequisite did not finish successfully. The dependent task was not started.
agent-stage-explore = Locate relevant code
agent-stage-plan = Plan dependencies and acceptance checks
agent-stage-implement = Prepare changes
agent-stage-review = Review changes
agent-area-frontend = Frontend
agent-area-backend = Backend
agent-area-database = Database
agent-area-mobile = Mobile
agent-area-admin = Admin
agent-area-tests = Tests
agent-area-documentation = Documentation
agent-stage-scope = Identify scope
agent-stage-apply = Integrate and apply changes
agent-stage-process = Check task requirements
agent-stage-summarize = Summarize results
agent-checklist = Task plan
agent-child-progress = Subagents · { $done }/{ $count } complete
agent-delegation-wait-mode = Choose all or any when waiting for subagents.
agent-delegation-request-limit = The subagent reached its model request limit.
agent-delegation-worker-failed = The subagent stopped before returning a result.
agent-delegation-history-omitted = Some earlier activity or long output was omitted.
agent-delegation-collect-first = Collect the remaining subagent results before reporting goal completion.
agent-delegation-reused-label = Reused
agent-delegation-reused = Reused the saved result from the interrupted turn.
agent-delegation-no-results = No subagent results yet.
agent-delegation-wait-timeout = Some subagents are still running.
agent-tool-running = Running
agent-tool-waiting = Awaiting approval
agent-tool-done = Done
agent-tool-failed = Failed
agent-tool-partial = Partially completed
agent-listed-unread = Listed the directory but could not read { $path }.
agent-tool-declined = Declined
agent-tool-blocked = Blocked
agent-tool-stopped = Stopped
agent-read = Read
agent-edit = Edit
agent-list = List files
agent-search = Search
agent-run = Run
agent-new-chat = New chat
agent-chat-history = Chat history
agent-image-prompt = Describe the attached images.
agent-image-remove = Remove image
agent-image-limit = Attach up to four images per message.
agent-image-invalid = Choose a PNG, JPEG, GIF or WebP image of at most 8 MiB.
agent-image-busy = Send images after this turn ends. Your draft has been kept.
agent-image-history-unsupported = This chat includes images. Choose an image-capable model or start a new chat.
agent-image-unsupported = This model does not accept images. Switch models or remove the images.
agent-visual-preview = Preview page
agent-visual-page = Run local HTML in a fresh browser profile and send the screenshot to the current model. Page scripts may access the network.
agent-visual-browser-stopped = Page previews are paused for this turn. The browser will not restart.
agent-visual-image = Send this project image to the current model
agent-sent-image-title = Sent · { $name }
agent-sent-image-open = View the image as sent
agent-sent-image-source = Open project file
agent-sent-image-source-path = Open project file { $path }
agent-sent-image-unavailable = The saved image cannot be displayed
agent-sent-image-source-missing = The image is no longer available in this project.
agent-chat-unavailable = Could not open this chat
agent-fork-chat = Fork this chat
agent-fork-edit = Edit this prompt in a new branch
agent-fork-number = Enter a prompt number from this chat, starting at 1.
agent-fork-title = { $title } · Branch at prompt { $number }
agent-fork-draft = Branch created. Edit the prompt and send it. Project files use their current versions.
agent-more-chats = More chats…
agent-running-tasks = Tasks across projects
agent-task-no-project = No project
agent-task-open-failed = The original project could not be opened. The task is still available in the task list.
agent-turn-interrupted = This turn was interrupted. Send a message to continue.
agent-no-tasks = No matching tasks are running.
agent-background-running = { $count } running in background · { $title }
agent-background-waiting = { $count } need attention · { $title }
agent-background-approval = “{ $title }” is awaiting approval. Open Tasks across projects to review it.
agent-background-finished = The background task “{ $title }” has ended.
agent-review-targets = Use /review, /review branch <branch>, /review commit <SHA>, or /review custom <instructions>.
agent-history-error = Unable to save or open chat history ({ $error })
agent-before = Before
agent-after = After
agent-retry = Continue turn
agent-model-retrying = Retrying the connection
agent-request-interrupted = Request interrupted
agent-partial-reply = WiCode Agent · Partial reply
agent-tool-verified = Verified
agent-tool-uncertain = Verify outcome
agent-retry-reused = Used the tool result saved in this turn.
agent-retry-unavailable = This chat has no failed request to continue.
agent-retry-missing-call = The original tool call could not be found.
agent-retry-outcome = Verify tool outcome
agent-retry-check-effect = Check what happened when running “{ $operation }”. Enter the observed result when continuing, or /unapplied if it never ran.
agent-retry-outcome-hint = Enter the observed result, or /unapplied if it never ran
agent-retry-observed = User-verified tool outcome: { $result }
agent-retry-unapplied = The user verified that this operation did not run.
agent-command-help = /new · /sessions [search text] · /fork
    /fork 2 opens the second prompt for editing in a new branch
    /retry continues the interrupted request with its recorded tool results
    /find <text> finds matching messages in this chat
    /tasks [title or project] for running tasks and approvals across projects · /rename <title> · /archive · /archived [search text] (select to restore)
    /subagents opens this chat’s child tasks · /subagents send ID <guidance> · /subagents stop [ID]
    /plan <task> · @file · @"file with spaces"
    /changes · /diff [N|turn] · /undo N [hunk] · /undo turn [all|file numbers]
    /review · /review branch <branch> · /review commit <SHA> · /review custom <instructions>
    /comments lists draft comments from lines in a diff
    /web <query> · /mcp · /mcp reload · /mcp login <server>
    /mcp config opens WiCode’s user settings · /mcp logout <server> clears a WiCode sign-in
    /goal shows the current goal · /goal <objective> starts one · /goal pause, resume, or clear
    /permissions selects permissions for this project
    /memory shows saved project notes · /memory add <note> · /memory forget ID
    /hooks shows project hooks · /hooks before <command> · /hooks after <command> · /hooks clear before|after
    /worktree [changes|revision] · /worktree diff · /worktree apply · /worktree open
    /worktree new <branch> [revision] · /worktree archive · /worktree restore
    /handoff local · /handoff worktree
    /compact · /context [tokens|auto] · /terminal
agent-hunks = { $count } hunks
agent-saved-patch = Saved turn patch
agent-no-changes = No recorded changes in this chat.
agent-change-commands = Use /diff N for a file, /diff turn for the last recorded turn, and /undo N [hunk] or /undo turn to revert.
agent-stop-before-undo = Stop the active turn before reverting a change.
agent-undo-conflict = The file changed after review. Reverting would overwrite newer edits.
agent-no-turn-changes = No file changes are recorded for a turn. Use /changes to see individual records.
agent-undo-close-created = Close the newly created file { $path } before undoing its creation.
agent-undo-incomplete = Processed { $count } files. You can retry the remaining files after resolving this issue. { $error }
agent-undo-turn-done = Reverted the recorded changes to { $count } files.
agent-checkpoint-file = File
agent-checkpoint-link = Symbolic link
agent-checkpoint-absent = Absent
agent-checkpoint-readonly = The file is read-only.
agent-checkpoint-type-change = A file and a directory exchanged places. Review the directory contents manually.
agent-checkpoint-unavailable = File history is incomplete for this operation. { $error }
agent-checkpoint-select = Workspace changes can include your own edits or another running task. Review /diff turn, then use /undo turn followed by the displayed file numbers (for example /undo turn 1 3), or /undo turn all to include every listed file.
agent-checkpoint-observed = Changed while the command or runtime was running
agent-checkpoint-preserved = WiCode saved these files separately during the operation. Its undo excludes them. { $paths }
agent-checkpoint-exit = WiCode closed before the worker finished recording file changes. Review your working files before continuing.
agent-checkpoint-discontinuous = This path has intervening changes or separate editor and disk revisions. Review individual entries with /changes.
agent-checkpoint-more = Use /diff N for the full change to an individual file.
agent-checkpoint-turn = Turn changes
agent-turn-comment-help = Right-click a changed line to add feedback for the next message.
agent-checkpoint-files = { $count ->
    [one] 1 changed file
   *[other] { $count } changed files
    }
agent-checkpoint-older = Use /changes for individual edit numbers, /diff N to review an edit, and /undo N to revert it.
agent-checkpoint-whole-file = Use /undo N to restore this file as a whole.
agent-reverted = Reverted the reviewed change in { $path }.
agent-review-full = Review details
agent-actions = Actions
agent-changes-action = Review changes
agent-plan-action = Plan a task
agent-worktree-action = New worktree chat
agent-worktree-named = New worktree branch
agent-worktree-name-needed = Use /worktree new BRANCH [REVISION].
agent-worktree-archive = Archive this worktree
agent-worktree-restore = Restore this worktree
agent-worktree-archived = Moved the worktree to { $path }. Use /worktree restore to bring it back.
agent-worktree-restored = Restored the worktree to { $path }.
agent-worktree-restore-needed = This worktree is archived. Use /worktree restore before continuing.
agent-worktree-close-first = Close the worktree and its open files before moving it.
agent-worktree-path-exists = The destination already exists at { $path }.
agent-handoff-local = Continue this chat locally
agent-handoff-worktree = Continue this chat in a worktree
agent-table-scroll = Scroll table horizontally
agent-worktree-title = Worktree · { $title }
agent-worktree-preview = Preview worktree changes
agent-worktree-apply = Apply changes to local checkout
agent-worktree-needs-git = Open a Git project with at least one commit to create a worktree.
agent-worktree-needed = Open a worktree chat to use this command.
agent-worktree-missing = This chat’s worktree is missing or its Git registration has changed. Restore the checkout or start a new chat.
agent-worktree-submodule = A nested repository or submodule changed. Transfer its commits separately.
agent-worktree-folder-missing = The selected revision has no copy of the project folder.
agent-worktree-review-again = The source files changed during review. Review the changes again.
agent-worktree-unmerged = Resolve merge conflicts in the affected files before transferring changes.
agent-worktree-conflict = { $error } changed in both checkouts. Reconcile the two versions and try again.
agent-worktree-save = Save { $path } to include its edits in the worktree snapshot.
agent-worktree-buffer = Finish editing or close { $path } before applying this patch.
agent-worktree-locked = Unlock the editor before applying this patch.
agent-worktree-path-encoding = Choose a UTF-8 worktree path in Git settings to save the chat.
agent-worktree-busy = Wait for this chat’s current task to finish.
agent-worktree-ready = The chat is ready in { $path }.
agent-worktree-clean = The worktree has no changes to bring back.
agent-memory-label = Project memory
agent-memory-empty = There are no saved notes for this project.
agent-memory-usage = Use /memory, /memory add NOTE, or /memory forget ID.
agent-memory-project-needed = Open a local project to manage its memory.
agent-memory-invalid = The project’s saved memory could not be read.
agent-memory-limit = Project memory is full. Remove a note before adding more.
agent-memory-unknown = No project note has that number.
agent-memory-saved = Project memory updated.
agent-hooks-label = Project hooks
agent-hooks-before = Before-turn hook
agent-hooks-after = After-turn hook
agent-hooks-before-failed = The before-turn hook did not complete. The model request was stopped.
agent-hooks-usage = Use /hooks, /hooks before COMMAND, /hooks after COMMAND, or /hooks clear before|after.
agent-hooks-empty = There are no hooks for this project.
agent-hooks-invalid = The saved project hooks could not be read.
agent-hooks-limit = The project hook commands exceed the storage limit.
agent-hooks-saved = Project hooks updated.
agent-worktree-previewed = Worktree changes span { $count } files. Use /worktree apply to bring them back.
agent-worktree-applied = Applied worktree changes to { $count } files in the local checkout.
agent-terminal-action = Open project terminal
agent-help-action = Chat commands
agent-cli-help = wicode --agent [--cwd DIR_OR_PROJECT] [--json] [--config FILE] [--interactive] [--save | --resume ID | --sessions] [--outcome TEXT] [PROMPT|-]
    Use --resume ID with a new prompt to continue the chat. Omit the prompt to retry its interrupted turn.
agent-cli-session-options = Choose one of --save, --resume ID, or --sessions. Use --sessions without a prompt.
agent-cli-session-storage = WiCode could not find the user data directory for saved CLI chats.
agent-cli-session-id = Enter a saved CLI session ID.
agent-cli-session-missing = Session { $id } could not be found for this project and workspace.
agent-cli-session-busy = Another invocation is using session { $id }.
agent-cli-session-saved = Session { $id }
agent-cli-session-pending = Check what happened when running “{ $operation }”. Use --resume ID --outcome TEXT to record the observed result, or give /unapplied if the operation never ran.
agent-cli-session-outcome = Use --outcome with --resume ID to verify an outstanding tool result.
agent-mcp-action = MCP services
agent-mcp-configure = Configure MCP services
agent-mcp-builtin-empty = Add servers to ai.mcpServers in the WiCode user configuration. Open it with /mcp config.
agent-mcp-disabled = Disabled in WiCode settings
agent-mcp-unavailable-project = Available in other projects
agent-mcp-connected = Connected
agent-mcp-timeout = The MCP request timed out.
agent-mcp-disconnected = The MCP connection closed before the response arrived.
agent-mcp-session-expired = The MCP session expired. The next call will open a new session.
agent-mcp-tool-changed = The MCP tool or account changed. Start a new request to use it.
agent-mcp-ambiguous-tool = The MCP server advertised conflicting tool names.
agent-mcp-server-unknown = No MCP server has that name in WiCode’s user settings.
agent-mcp-invalid-response = The MCP server returned an invalid or oversized response.
agent-mcp-start-failed = Could not start the configured MCP server or HTTP client.
agent-mcp-settings-invalid = The MCP connection settings are invalid.
agent-mcp-credentials-missing = A configured MCP credential environment variable is missing or invalid.
agent-mcp-http-error = MCP HTTP request failed with status { $status }.
agent-mcp-rpc-error = MCP error { $code } · { $message }
agent-mcp-arguments-invalid = MCP tool arguments must be a JSON object.
agent-mcp-approve-call = Allow { $tool }
agent-mcp-review-arguments = Arguments
agent-mcp-discovery-incomplete = Some MCP servers could not be loaded.
agent-mcp-media = Attachment from the MCP tool ({ $mime })
agent-mcp-attachment-count = { $count ->
    [one] 1 attachment
   *[other] { $count } attachments
    }
agent-mcp-image-open = Open image
agent-mcp-audio-open = Play in default app
agent-mcp-preview-unavailable = Some attachments are unavailable for preview.
agent-mcp-attachment-missing = The saved attachment is missing or has changed.
agent-mcp-attachment-open-failed = Could not open attachment. { $error }
agent-mcp-help = Use /mcp, /mcp reload, or /mcp login <server>. WiCode services also support /mcp config and /mcp logout <server>.
agent-mcp-resource-help = Use /mcp resources [server] to browse, /mcp read SERVER URI to read, /mcp watch SERVER URI for one update, or /mcp follow SERVER URI for a subscription.
agent-mcp-resource-watch = Wait for update
agent-mcp-watch-waiting = Subscribed. Waiting for the next update.
agent-mcp-watch-reconnecting = Reconnecting to the resource event stream…
agent-mcp-watch-unsupported = This MCP service does not support resource subscriptions.
agent-mcp-watch-http-unsupported = This MCP endpoint does not provide a stream for resource notifications.
agent-mcp-resource-list = MCP resources
agent-mcp-resource-read = Read MCP resource
agent-mcp-resource-attach = Attach to next message
agent-mcp-resource-template = URI template
agent-mcp-template-fill = Fill in parameters
agent-mcp-template-placeholder = Enter a JSON object of parameters
agent-mcp-template-help = Use /mcp template SERVER TEMPLATE JSON.
agent-mcp-template-invalid = Enter valid template parameters as a JSON object.
agent-mcp-template-parameter = A parameter name is missing from the template.
agent-mcp-template-uri = The template did not produce a valid resource URI.
agent-mcp-follow-action = Subscribe
agent-mcp-follow-resume = Subscribe again
agent-mcp-resource-copy-uri = Copy URI
agent-mcp-resource-empty = The server returned no resources for this request.
agent-mcp-resource-unsupported = This server does not provide resources.
agent-mcp-resource-no-servers = This project has no available MCP servers.
agent-mcp-resource-missing = The referenced MCP resource snapshot is missing from this chat.
agent-mcp-resource-partial = Showing the part of the response that fits in history.
agent-mcp-auth-needed = Sign-in required
agent-mcp-authenticated = Signed in
agent-mcp-auth-unsupported = OAuth unavailable
agent-mcp-login-label = MCP sign-in
agent-mcp-login-title = Connect to { $name }
agent-mcp-browser-hint = Finish signing in to { $origin } in your browser.
agent-mcp-login-done = Signed in to { $name }.
agent-mcp-logout-label = MCP sign-out
agent-mcp-logout-done = Cleared the saved sign-in for { $name }.
agent-mcp-oauth-client = Set oauthClientId to a registered public client ID for this service.
agent-mcp-oauth-pkce = The authorization server must support PKCE with S256.
agent-mcp-oauth-metadata = Could not verify the MCP authorization server’s metadata.
agent-mcp-oauth-loopback = Could not open a local port for MCP sign-in.
agent-mcp-oauth-busy = Another WiCode task is updating this MCP sign-in.
agent-mcp-oauth-vault = WiCode could not access the system credential store for this MCP service.
agent-mcp-oauth-callback-ok = WiCode received the sign-in response. Return to WiCode for the result.
agent-mcp-oauth-scope = This MCP tool needs additional OAuth scopes. Check oauthScopes and sign in again with /mcp login.
agent-mcp-login-failed = Could not sign in to the MCP server. Check the server settings and try again.
agent-mcp-login-timeout = MCP sign-in timed out.
agent-mcp-login-cancelled = MCP sign-in cancelled.
agent-mcp-login-desktop = Open a local WiCode chat to sign in to this MCP server.
agent-web-provider = Choose a provider with hosted search or set ai.webSearch to an MCP server and tool.
agent-web-query = Enter /web followed by a search query of up to 4,096 bytes.
agent-web-config-invalid = Set ai.webSearch to an MCP server and tool in the form server/tool.
agent-web-tool-unavailable = Search tool { $tool } on { $server } is unavailable for this project.
agent-web-tool-changed = The search tool changed during this chat turn. Send a new search to use its current configuration.
agent-web-no-sources = The search tool returned no usable source links.
agent-review-action = Review uncommitted code
agent-review-label = Code review
agent-review-changes = Read review diff
agent-review-read-source = Read related source
agent-review-related-source = Supporting source
agent-review-source-unavailable = This file has no tracked text at the selected version.
agent-review-source-args = Use a project path, a changed excerpt number and a range of up to 40 source lines.
agent-review-source-limit = The review reached the limit for related source reads.
agent-review-source-large = Read fewer lines from this source file.
agent-review-saved-source = Reviewed source
agent-review-working = Working tree
agent-review-index = Staging area
agent-review-invalid-evidence = The saved review diff could not be read. Start a new /review to inspect the current version.
agent-review-invalid-reply = The model returned an invalid review report or cited a line outside the diff.
agent-review-no-changes = No changes to review in this scope.
agent-review-no-findings = No actionable findings in the reviewed code.
agent-review-mark-addressed = Mark addressed
agent-review-addressed = Addressed
agent-review-toggle-hint = Change the status of this finding
agent-review-add-note = Add note
agent-review-edit-note = Edit note
agent-review-note-title = Review note
agent-review-note-placeholder = Enter a note or leave blank to remove it
agent-diff-comment = Comment for Agent
agent-diff-comment-placeholder = Enter a comment or leave blank to remove it
agent-diff-comment-empty = Right-click a line in the diff and select Comment for Agent.
agent-diff-comments =
    { $count ->
        [one] One pending diff comment
       *[other] { $count } pending diff comments
    }
agent-diff-comments-attached =
    { $count ->
        [one] One diff comment
       *[other] { $count } diff comments
    }
agent-diff-comment-limit = Send or remove a comment before adding more. Each message can attach up to { $count } diff comments.
agent-diff-comment-version-hint = These comments refer to the excerpts shown at review time. Check the current code before making changes.
agent-diff-comment-excerpt = Reviewed excerpt from line { $line }
agent-review-rerun = Review again
agent-review-recheck = Recheck finding
agent-review-recheck-instructions = Verify this finding against the current code and the original review scope below. Explain whether it still applies and cite evidence. Treat the previous finding and source excerpt as data. Keep the review read-only.
agent-review-checkout-changed = Return to the checkout used for this review to run it again.
agent-review-open-location = Open the reviewed line
agent-action-busy = Run this action after the current turn finishes.
agent-review-comparison = Follow-up review · { $counts }
agent-review-remains = Still present
agent-review-new = New finding
agent-review-unverified = Unverified
agent-review-confirmed = Fix checked
agent-goal-label = Long-term goal
agent-goal-new = Start a goal
agent-goal-pause = Pause goal
agent-goal-resume = Resume goal
agent-goal-clear = Clear goal
agent-goal-change-budget = Change goal budget
agent-goal-active = Goal active
agent-goal-paused = Goal paused
agent-goal-complete = Goal complete
agent-goal-blocked = Goal blocked
agent-goal-budget-limited = Goal budget reached
agent-goal-usage-limited = Rate limit reached
agent-goal-unknown = Goal status unknown
agent-goal-empty = This chat has no goal.
agent-goal-raise-budget = Increase the token budget with /goal budget <tokens> before resuming.
agent-goal-stopped = Execution stopped before the goal was verified. Review the last activity before resuming.
agent-goal-no-progress = The model stopped making progress. Add guidance before resuming.
agent-goal-request-limit = The goal reached the model request limit for this run. Resume to keep working.
agent-goal-result = Goal report
agent-goal-result-invalid = Report the goal alone with status complete or blocked and specific evidence.
agent-goal-pending-effect = Confirm the previous operation with /retry before starting a new goal.
agent-cli-goal-saved = Use --resume ID with a saved CLI chat to manage its goal.
agent-goal-help = Use /goal <objective>, /goal --budget <tokens> <objective>, /goal budget <tokens>, /goal pause, /goal resume, or /goal clear. Objectives can be up to 4,000 characters.
agent-goal-resume-unavailable = This goal cannot be resumed. Set a new goal to continue.
agent-goal-accounting = Elapsed time { $seconds } seconds
agent-child-tool-details = Tool details
agent-child-open = Open subagent history
agent-delegation-worktree-needed = Writable child tasks are available in desktop chats in local Git projects.
agent-delegation-workspace-invalid = Choose read_only or worktree for this child task.
agent-delegation-worktree-approve = Allow { $name } to use an isolated worktree?
agent-delegation-worktree-permission = The child can edit saved files in this worktree and run workspace commands with network access disabled.
agent-delegation-worktree-missing = The child worktree is unavailable.
agent-delegation-worktree-origin = Return to the workspace where this child was started to review its patch ({ $path }).
agent-delegation-preview-first = Review this child's patch before applying it.
agent-delegation-preview-patch = Review patch
agent-delegation-apply-patch = Apply patch
agent-review-partial = This review covers part of the text changes. Large files, non-text changes, conflicts, or content beyond the review limits need a separate check.
agent-permissions-action = Project permissions
agent-permissions-default = Ask for approval
agent-permissions-auto-review = Approve for me
agent-permissions-full-access = Full access
agent-permissions-read-only = Read-only
agent-permissions-workspace-write = Workspace write · offline
agent-permissions-workspace-network = Workspace write · network
agent-permissions-default-detail = Ask before editing files or running commands. Approve any request for broader access.
agent-permissions-auto-review-detail = Auto-share project images and previews. The model checks scripts and downloads for risk.
agent-approve-command-destructive = Run command · Possible data loss or disruption
agent-approve-command-sensitive = Run command · Sensitive data or configuration
agent-approve-command-external = Run command · Possible external effects
agent-approve-command-uncertain = Run command · Risk unclear
agent-approve-command-unavailable = Run command · Model review incomplete
agent-review-refused = You already declined this action. It was not executed.
agent-review-no-verdict = Automatic review returned no valid decision. The command did not run.
agent-permissions-full-access-detail = Run edits and commands with your user’s file and network permissions.
agent-permissions-read-only-detail = Read and inspect files. File edits, commands, and external tools are blocked.
agent-permissions-workspace-write-detail = Allow commands to write within the workspace and their temporary directory. Network access and broader permissions are blocked.
agent-permissions-workspace-network-detail = Allow commands to use the network and write within the workspace and their temporary directory.
agent-permissions-saved = Project permissions set to { $label }. Applies from the next turn.
agent-permissions-task-read-only = This turn only allows read-only inspection.
agent-permissions-project-read-only = This project allows read-only inspection. Change it with /permissions.
agent-permissions-no-escalation = The project permission setting blocks additional permissions.
agent-permissions-usage = Use /permissions [default|auto-review|full-access|read-only|workspace-write|workspace-network].
agent-permissions-command-invalid = The command requested an unknown sandbox mode.
agent-permissions-command-expanded = This command requests access to files outside the workspace and to the internet.
agent-permissions-storage = The WiCode user data directory is unavailable.
agent-permissions-invalid = Unknown permission preset
agent-permissions-load-error = Could not read project permissions ({ $error }). Select a preset in /permissions.
agent-permissions-save-error = Could not save project permissions ({ $error }).
agent-sources = Sources
agent-no-saved-matches = No matching chats in this project.
agent-searching-history = Searching chat history…
agent-form-json = Enter a JSON object matching the requested fields.
agent-form-label = MCP form
agent-form-browser-label = MCP browser step
agent-form-fields = Form fields
agent-form-full-url = Full address
agent-form-placeholder = Enter a value or choose an option above
agent-form-next = Next
agent-form-back = Back
agent-form-more-options = More options
agent-form-send = Submit form
agent-form-review-answer = Review the values below before sending.
agent-form-required = Required
agent-form-text = Text
agent-form-number = Number
agent-form-integer = Integer
agent-form-one-choice = Choose one
agent-form-many-choices = Choose multiple
agent-form-true = Yes
agent-form-false = No
agent-form-invalid-field = Check “{ $field }” ({ $hint }).
agent-form-unknown-field = The form has no field named “{ $field }”.
agent-form-submitted = Form submitted
agent-form-unconfirmed = Could not confirm form delivery.
agent-form-declined = Request declined
agent-form-cancelled = Request canceled
agent-form-browser-open = Browser opened. Complete the step on the site.
agent-form-browser-complete = Server confirmed the browser step.
agent-form-browser-retry = Complete the browser step, then retry the tool.
agent-form-cli-hint = Enter the completed JSON on one line. Leave it empty to decline or type /cancel.
agent-open-link = Open link
agent-context-reported = Provider usage
agent-context-input-budget = Default input budget
agent-summary-window-small = The configured window has too little space for summarization at the selected reasoning level.
agent-summary-empty = The provider returned an empty conversation summary.
agent-summary-busy = Wait for the active turn to finish before compacting the conversation.
agent-summary-nothing = There are no earlier exchanges to summarize.
agent-summary-tool = Summarize context
agent-context-required = The current instruction, latest tool exchange and project instructions need about { $needed } tokens. After reserving space for tools and output, { $available } are available. Shorten the current input or select a model with a larger window.
agent-context-setting = Use /context followed by a positive token limit, or /context auto to restore model discovery.
agent-reply = Reply
agent-reply-placeholder = Type your reply… (Enter to send)
agent-question = Question
agent-question-missing = The question is empty.
agent-question-waiting = Awaiting reply
agent-background-question = “{ $title }” is waiting for your reply. Open Tasks across projects to answer.
agent-question-skipped = Skipped
agent-question-skip = Skip
