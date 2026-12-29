# codex-prism changelog

User-visible changes to codex-prism. Version-specific installation instructions
and detailed release notes are in [docs/releases](docs/releases/README.md).

## Unreleased

- Project settings now separates new data sources from existing ones in a wider dialog. Expand groups by type and individual sources to edit them.
- Test each remote directory separately on an SSH connection. Opening an extra blank directory no longer blocks saving other sources.

- Generic HTTP sources now follow redirects that add a missing trailing slash to a directory URL.

## 1.9.1

- Adjust the font size for messages, prompts, and Plan questions in Settings → Chat or press Ctrl++ / Ctrl+- (Cmd on macOS) while chat has focus. The settings text previews the size, and changes apply across projects and open windows independently of the LaTeX editor.

- Refine plan now prompts for feedback in the chat composer. Go back to the plan choices without losing your draft.

## 1.9.0

- Export PDF opens the save dialog in the main document’s folder by default.

- Follow remote Codex research in its owning chat. Expand a `remote_research` row to follow messages and commands live or in chat history. Long delegated prompts have their own disclosure.

- Set up a new project with an optional Codex conversation. Review the project location, sources, first writing task, and shared instructions before creating it.

- New SSH connections appear below the add buttons with the host field focused.

- Data-source settings distinguish field labels from editable values in both light and dark themes.

- In Files, a blue dot marks unsaved edits and an amber dot marks saved LaTeX source changes awaiting a Git commit.

- Paste web links with section anchors into project data sources. Preview readable content and let Codex follow public references with its available web tools.

- Register HTTP resources and service APIs as project data sources. Chats can query live metrics and save figures or data into their proposals.

- PDF exports use the previewed document’s filename, so a paper and its supplement have distinct suggested names.

- Keep now stores compact PDF previews with their SyncTeX sources and reclaims superseded accepted builds in the background.

- Dragging the PDF divider defers fitting the pages until the panel width settles.

- Toggle math hover previews from the LaTeX editor with Ctrl+Shift+M (Cmd+Shift+M on macOS).

## 1.8.4

- Hover over math in the LaTeX editor to preview it as you write, including equations with cross-reference labels. Toggle this in Settings → Editor.

- Open Keyboard shortcuts beside the GitHub icon in either sidebar footer for platform-specific keys and focus hints.

- Find and replace in the current source file with match case, whole word, and regular expressions. Use Ctrl+F for Find and Ctrl+Shift+F for Replace (Cmd on macOS).

- The LaTeX editor recognizes matching frame and document endings in Beamer slides with spaced closing commands or verbatim examples.

- Chats default to GPT-6.2 Sol with High reasoning effort when a project has no saved preference.

## 1.8.3

- Opening the LaTeX editor shrinks a manually enlarged chat input to keep its controls visible. Closing the editor restores the preferred height.

- The LaTeX edit notice identifies the chat by its tab number when an agent is working or changes are awaiting review.

- Typing in the LaTeX editor updates the document immediately without redrawing the PDF preview or closed chat attachment picker on each keystroke.

- Codex automatically reviews permission requests in project chats. Choose **Ask me** in **Settings → Provider → Approval handling** to review requests yourself across all projects.

- After compiling a manual LaTeX edit, the PDF preview follows the most recently edited line when SyncTeX can locate it.

- Drag across lines in the PDF preview to select and copy a sentence.

- Drag the Changes ready panel’s horizontal grip to give expanded diffs more room. Double-click it to restore automatic sizing.

- Approve or deny an MCP tool call from its chat, including remote research on SSH data sources. Choose **Allow always** when Codex offers to remember the approval for future calls.

- Use Paper view in the PDF toolbar to read across the full workspace. Press Escape or click the button again to return to the split view.

- Closing and reopening a project preserves the selected chat without adding an empty tab.

- Capture & Ask uses a compact crosshair button in the PDF toolbar. Hover over it to see its name and keyboard shortcut.

## 1.8.2

- The PDF panel divider has a wider grab area and a visible grip for resizing the preview.

- Conflict repair keeps full file contents in the repair workspace. Existing chats show a short summary for older repair prompts that embedded file contents.

- Search the focused PDF with Ctrl+S or Ctrl+F (Cmd on macOS). Enter and Shift+Enter move between highlighted matches.

- Select the active branch below the project title to switch branches or preview remote work. Work on Git branches in the normal editor, park branch-specific chats and proposals, publish a local branch, and merge document changes into the active branch.

- Browse remote branches and GitHub or Gitea pull requests over the configured Git transport from Collaboration, choose a PR comparison branch, inspect changes, and compile a pinned revision independently of the writing project.

- The LaTeX editor completes standard, package and project commands and suggests citation keys from the document’s bibliography while you type. Inside `\ref{}` and `\eqref{}`, it suggests labels from the document and its included files.

- Reclaim cached proposal PDFs and build inputs after Keep or Discard, including older resolved proposals on startup.

- SSH data sources automatically locate Codex in common installation folders, including nvm, when the SSH shell cannot find it on PATH.

- Add a [migration guide for OpenAI Prism projects](docs/openai-prism-migration.md).

## 1.8.1

- The chat indicator distinguishes starting a turn from connecting to the local Codex server.

- File data sources import opaque PNG and BMP images as quality-90 JPEG copies by default. Turn off conversion in the data source editor to keep their original format.

- Add file data sources from project settings while another chat is working or awaiting review. New chat workspaces include the saved files.

- Label the automatic model choice “Codex default” so the selected model appears only once in the chat menu.

- Plan mode uses composer questions for unresolved choices that would change the plan, including with Codex servers that advertise only the Plan preset.

- Keep chat drafts editable while history loads. Project file operations run off the native UI thread, and the desktop preview transfers PDF bytes in binary form.

- Keep preserves the reviewed PDF and its scroll position when the accepted inputs match. If a merge requires compilation, the reviewed PDF stays visible until the replacement is ready.

- Choose a parent folder for every new project, including projects created from private templates.

## 1.8.0

- Add built-in asynchronous Git collaboration through GitHub and Gitea: connect or open shared repositories, configure contributor identity, and use HTTPS credentials or existing SSH configuration.
- Synchronize connected projects after explicit Save or Keep and check for incoming updates on project opening or focus. Autosave remains local; incoming conflicts become isolated, reviewable agent proposals.
- Request manuscript reviews in isolated local branches/workspaces. Read findings beside the PDF, save reports independently, accept selected tracked document files, or retain suggestions for later conflict-aware acceptance.
- Make collaboration status and review access available in the sidebar, with stable layout during synchronization, connection settings from its heading, and clearly marked reviewer chats.
- Explain locked LaTeX editing above the editor, link to chats with running work or pending changes, and highlight the explanation when an edit is attempted. Selection and copying remain available.

## 1.8.0-dev

Development prerelease from `feat_init_git_collab`; 1.7.1 remains the stable release.

- Keep the collaboration sidebar stable during synchronization: use the blue sync icon and the activity indicator below chat instead of temporary sync and cancel rows.
- Open shared-project settings from the Collaboration heading, show the connected repository address in the sidebar, and manage existing connections and disconnection in the settings dialog.
- Add a small gap between the outline and Collaboration section in the sidebar.
- Consolidate manual synchronization into the Collaboration heading icon, removing the separate Sync now row; highlight the icon in blue during automatic or manual synchronization. Local projects use the icon to refresh reviews.

- Use compact sidebar rows for collaboration actions, highlight Request review in purple, and list saved, local, and pending reviews directly for one-click opening.
- Center the Collaboration sidebar heading and add a people icon to match neighboring sections.
- Save reviewer findings independently of suggested manuscript edits. Keep selected tracked files, defer or discard other suggestions, and reopen locally retained reports even after discard; saved reviews allow independent editing and later conflict-aware acceptance.
- Open reviewer findings in closable tabs beside the PDF, with readable Markdown, highlighted source references and quotes, tables, and equations for pending and saved reviews.
- Mark reviewer chat tabs with a persistent purple dot and Review label, alongside the orange indicator for pending changes.
- Give review instructions a wider dialog and a multiline field that grows with the text.
- Add a unified GitHub/Gitea connection flow, API-based contributor identity, optional native credential storage, and independent HTTPS/SSH Git transport.
- Synchronize connected repository-root projects after explicit Save or Keep, with offline/error status, isolated merges, and agent proposals for conflict resolution. Autosave remains local.
- Add on-demand manuscript reviews on local branches/worktrees, with saved findings, proposed edits, ordinary diff/PDF review, and Keep acceptance. Review branches remain local.

## 1.7.1

- Announce newer releases every 12 hours and link to manual downloads. Defer updater signing and in-app installation; release packages require no updater keys.

- Show a consistent loading message while preparing chat history instead of briefly displaying an unformatted final message.

- Switching chat tabs jumps directly to the latest messages without animated scrolling. Keep large recent conversations mounted and load restored histories from their latest page instead of replaying old messages.

- Retain recent chat transcripts for faster tab switching, defer cold transcript formatting, and queue tab-selection persistence outside the click path.

- Stage project opening: display source and existing PDFs early, restore the active chat first, report loading phases, and recover from opening errors with Retry.

- Show the workspace immediately while opening projects, load TeX sources with bounded concurrency, defer ancillary files and images, and avoid duplicate history loading.

- Persist project PDF thumbnails across restarts and reuse the renderer while browsing projects. Cached cards appear before background PDF checks.

- Explain ongoing agent, proposal, and PDF activity below the chat composer without polling or typing-triggered updates. Keep progress remains tied to its originating chat when switching tabs.

- Speed up switching between chat PDFs with two rendering workers, foreground page priority, and a bounded cache of rendered pages.

- Avoid false LaTeX warnings from syntax trees awaiting publication; fix missing-document warnings in included files and show the full document outline across literal `\input`/`\include` files, with continuous slide numbering and navigation to each source. Resolve included files to their owning document before unrelated standalone figures.

- Cancel obsolete PDF preview requests and analyze changed pages in a background worker, keeping the visible PDF usable and preserving the automatic jump to the first change.

- Reduce chat typing latency by avoiding unrelated PDF and review redraws and batching draft autosaves, while retaining immediate text updates and flushing drafts on navigation or close.

- Highlight Plan mode and show agent questions in the chat composer, with explicit selected-answer colours, a separate submit action, and selections preserved when switching chats.

- Fix PDF-to-LaTeX navigation for included files and cached PDFs. Remove ambiguous word-based jumps and verify source lines against the displayed build.

- Open project settings by clicking the Data sources heading in the sidebar.


- Distinguish agent commands, file/image access, research, progress, approvals, and outcomes with small coloured icons and labels. Expanded commands use shell syntax highlighting.

- Use a restrained light/dark syntax palette in the LaTeX and BibTeX editor, with matching language-aware highlighting for chat code blocks. Streamed text remains immediately visible.

- Build completed chats’ PDFs in the background with up to three concurrent compilations. Switching tabs reuses each chat’s saved PDF without rebuilding, including with Incremental disabled.

- Show matching sources' files and directories directly in `@` completion, below whole-source choices, without an extra Browse files step.

- Clear submitted chat text immediately, before data-source validation or agent startup. Restore failed prompts without overwriting newer drafts.

- Reference entire data sources with `@source:` or `@source:/`, and select directories through completion. Imported-file groups include only registered files; local and SSH sources are explored on demand.

- Clear the chat composer as soon as Codex accepts a prompt, including data-source references, without waiting for review refresh. Failed submissions and newer drafts retain their text.

- Correct new-project writing instructions to describe ordinary Git history and acceptance through Keep. Existing project instructions are preserved.

- Share file-exclusion classifications across workspaces, templates, history, and the file navigator; consistently omit Beamer auxiliary and compound build outputs while retaining PDF assets and tracked history inputs.

- Share project creation across blank, built-in, and private templates; retries preserve existing source and avoid duplicate file imports and chats after a failed open.

## 1.7.0

- Unify copied reference files, local directories and SSH directories as project data sources, available during creation and in project settings. Existing attachments are registered once; file sources share a single sidebar availability row.
- Configure local read-only data-source directories in project settings, view their availability in the sidebar, and share their paths with all project chats from the next turn.
- Add per-project SSH data sources backed by existing remote Codex servers, with connection tests, availability indicators, remote research/computation, and bounded imports into the owning chat’s proposal. Remote source protection is instruction-based.
- Add `@source-id:/path` completion in chat for registered files and local/SSH directories, with on-demand browsing, stable source IDs, quoted paths, and reference validation for prompts and steering.
- Add a persisted Incremental compilation toggle next to Auto and Changes. Disabling it forces full main-document and proposal build requests while preserving Keep PDF reuse.
- Shorten repeated main-document compilation to one LaTeX pass when recorded dependencies and unchanged auxiliary state prove it safe; uncertain and bibliography builds retain the full pass sequence.
- Skip unchanged BibTeX/Biber processing during incremental compilation when generated controls, resolved databases/styles, tool identity, and bibliography output are verified. Unsupported Biber sources/configuration retain full processing.
- Return chats with completed, unchanged turns to the latest main-document PDF instead of retaining an empty proposal with an older preview. Recover existing empty proposals on restart while preserving pending edits and repairs.
- Move Capture & Ask to Ctrl+Shift+X (Cmd+Shift+X on macOS), restoring the standard cut shortcut in the chat composer and other text fields.
- Simplify the README's platform quickstart and highlight parallel writing, Git history, private templates, and data sources; move detailed setup and operational documentation into `README_AGENTS.md`.

[Release notes](docs/releases/1.7.0.md)

## 1.6.6

- Double-click LaTeX text to show its matching PDF position, falling back to the nearest mapped line in the same file, while retaining word selection.
- Discover existing Windows Codex installations in WinGet package and machine link directories, and continue discovery when WinGet reports Codex is already installed.
- Recall sent prompts with Up in an empty chat composer; use Down to return through history to an empty draft.
- Open project settings from the project title to rename the project and edit its shared prompt.
- Remember the last chat model and reasoning effort separately for each project.
- Add persistent project instructions shared by all chats and applied to each new turn.

[Release notes](docs/releases/1.6.6.md)

## 1.6.5

- Prevent Windows prerequisite setup from upgrading existing Codex or MiKTeX installations through WinGet.

[Release notes](docs/releases/1.6.5.md)

## 1.6.4

- Default PDF export to High quality (300 dpi), with Compact (150 dpi) and Original alternatives.
- List Beamer frames in the outline, including frame titles, untitled slides, and editor/PDF navigation. Custom commands that generate frames are not expanded.
- Reveal the source panel when opening a file from the Files navigator.
- Navigate newly compiled agent PDFs to the earliest page mapped to changed source; retain the current page when no location can be mapped.
- Mark chat tabs with an amber dot when their changes await review.

[Release notes](docs/releases/1.6.4.md)

## 1.6.3

- Add native Codex Plan mode, toggled with Shift+Tab in the idle composer, with per-chat persistence and inline Implement/Refine actions.
- Release empty planning workspaces while preserving pending document edits.
- Reuse reviewed PDFs when accepted build inputs match, preserving captured sources and SyncTeX navigation; rebuild when inputs differ or artifacts are unavailable.
- Fix accepted-build SyncTeX paths on Windows.
- Show landscape previews without cropping in project lists, folders, and My Templates.
- Collapse command executions in chat while retaining expandable commands, status, and exit codes.
- Improve release handling for Windows line endings and GitHub draft creation delays.

[Release notes](docs/releases/1.6.3.md)

## 1.6.2

- Add Windows installation, prerequisite discovery and setup, and GitHub release builds for Windows, Linux, and macOS.
- Improve outline/PDF navigation after source shifts and failed builds, including Windows path normalization.
- Include locally referenced figures in document-history commits, including PDF figures, while excluding compiled document output.
- Fix AppImage icons and validate packages after extraction.

[Release notes](docs/releases/1.6.2.md)

## 1.6.1

- Restore project chat tabs, conversations, and unsent drafts after restart.
- Refresh PDF rendering after display-density changes and foreground restoration.
- Add Copy link address to chat links.
- Hide Keep for proposals without changed files.
- Make scientific skills available through Settings without automatic onboarding.

[Release notes](docs/releases/1.6.1.md)

## 1.6.0

- Run chats concurrently in isolated project copies with per-chat Keep and Discard.
- Merge non-overlapping edits into the latest main document; report conflicts atomically and offer Fix with agent.
- Keep PDF previews visible during agent work and select each chat's PDF when switching tabs.
- Use shortened requests as acceptance commit subjects, with optional full prompts.
- Organize projects into virtual folders and preview existing PDFs without compilation.
- Continue Markdown lists with Shift+Enter and correct template-preview resizing.

[Release notes](docs/releases/1.6.0.md)

## 1.5.1

- Store document history in ordinary Git repositories with descriptive acceptance commits.
- Add Keep all and numbered outline navigation to PDF locations.
- Improve typing, scrolling, zoom responsiveness, and automatic compilation scheduling.
- Add optimized PDF export through Ghostscript while retaining original-quality export.

[Release notes](docs/releases/1.5.1.md)

## 1.5.0

- Add private local templates, previews, and creation from complete starter documents and assets.
- Add optional visual change reports with before/after excerpts and navigation.
- Add resizable chat input and persistent editor font sizes.
- Import uploaded images into project image folders and improve PDF export naming.

[Release notes](docs/releases/1.5.0.md)

## 1.4.2

- Reduce review overhead with on-demand content loading and background diff computation.
- Refresh project files incrementally, batch chat rendering, and avoid redundant recompilation.
- Fix initialization of empty legacy history repositories.

[Release notes](docs/releases/1.4.2.md)

## 1.4.1

- Fix a PDF resize-observer loop that kept the frontend busy while idle.
- Improve legacy history migration, macOS Codex discovery, and project-path handling.
- Add LaTeX environment guidance in Settings.
- Extract the shared headless Rust backend from the desktop host.

[Release notes](docs/releases/1.4.1.md)

## 1.4.0

- Establish codex-prism's Codex-powered scientific-writing workflow with project conversations, attachments, change review, and PDF preview.
- Add optional automatic recompilation, load existing PDFs, and improve bibliography processing and diagnostics.
- Standardize on system TeX Live and remove embedded Tectonic and unused integrations.
- Make Python environments and scientific skills optional.

[Release notes](docs/releases/1.4.0.md)

## Upstream history

codex-prism was forked from [Claude Prism](https://github.com/delibae/claude-prism).
Earlier upstream releases and tags are not codex-prism releases. Historical
package logs are retained in [the desktop archive](apps/desktop/CHANGELOG.md)
and [the native-host archive](apps/desktop/src-tauri/CHANGELOG.md); Git history
preserves the full upstream development record.
