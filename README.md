<h1 align="center">
  <img src="./apps/desktop/src-tauri/icons/icon.png" width="48" height="48" align="absmiddle" alt="codex-prism logo" />
  codex-prism
</h1>

<p align="center"><strong>Write papers, slides, and reports with parallel Codex chats, LaTeX, and PDF review.</strong></p>

Work on several parts of a document at once, review the results, and keep the changes you want. codex-prism brings your local files, AI conversations, compiled PDF, and Git history into one desktop workspace.

<p align="center">
  <a href="docs/images/features/workspace.webp"><img src="docs/images/features/workspace.webp" width="900" alt="Dark workspace with LaTeX source, a Codex chat about the morning peak, and the compiled air quality paper." /></a>
</p>

[Download](https://github.com/beniz/codex-prism/releases/latest) · [Quickstart](#quickstart) · [Migrate from OpenAI Prism](docs/openai-prism-migration.md) · [Features](#features) · [Technical reference](README_AGENTS.md)

## Features

Follow a sample paper, *Urban Air Quality Forecasting*, from the first prompt to manuscript review. The examples use fictional data, simulated chats, and a sample Git repository.

### Start a project with a conversation

Open **Set up with Codex** and describe what you want to write. Point Codex to the station readings and ask for a plot of measured and predicted air quality. Review the folder, sources, shared instructions, and first task before creating the project. You can start from a blank document or [your own template](README_AGENTS.md#private-templates).

<p align="center">
  <a href="docs/images/features/setup.webp"><img src="docs/images/features/setup.webp" width="480" alt="Codex turns a request about hourly measurements into a first task and shared writing instructions." /></a>
</p>

### Bring data into the paper

Add a protocol PDF, link a directory of station readings, paste a URL, or connect to a [remote research server over SSH](docs/ssh-data-sources.md). Files are copied into the project when you save. Directories stay where they are. You can also [connect a service API](#everyday-tools) for live metrics.

Type `@` and press Tab to [choose a source](#data-source-references) in any project chat. Try asking Codex to compare `@stations:` with `@forecasts:` and plot the largest errors.

<p align="center">
  <a href="docs/images/features/sources.webp"><img src="docs/images/features/sources.webp" width="640" alt="Four examples show how to add files, link a local directory, enter a web address, and connect an SSH host and remote directory." /></a>
</p>

### Work on revisions in parallel chats

Ask one chat to sharpen the introduction, another to revise Figure 1, and a third to explain the study’s limitations. Each chat works on its own copy. Switch tabs to see each proposal’s PDF, or send a follow-up to refine just that version.

<p align="center">
  <a href="docs/images/features/chats.webp"><img src="docs/images/features/chats.webp" width="860" alt="Three chat tabs preview separate changes to the introduction, Figure 1, and the limitations section." /></a>
</p>

### Check the compiled PDF before you keep an edit

Turn on **Changes** to compare the original and revised figure in the PDF preview. In this example, square markers make the forecast easier to follow in print. The new caption says how far the forecast fell short at each peak.

**Keep** merges that chat’s whole proposal into the latest document and records a Git commit. Conflicts leave the main document untouched. Other proposals stay open. You can inspect or restore accepted versions in **History**.

<p align="center">
  <a href="docs/images/features/pdf.webp"><img src="docs/images/features/pdf.webp" width="900" alt="The revised forecast plot and caption appear beside the chat and a visual comparison of the two plots." /></a>
</p>

### Write with coauthors on GitHub or Gitea

Choose **Connect shared project** to work together through Git. Autosave stays local. **Save** and **Keep** schedule synchronization with the connected branch. Under **Project branches**, [preview a collaborator’s branch or pull request](docs/collaboration.md#review-a-collaborators-branch-or-pull-request) without switching away from your draft.

<p align="center">
  <a href="docs/images/features/branches.webp"><img src="docs/images/features/branches.webp" width="580" alt="Project branches lists two pull requests and offers to preview remote work while staying on main." /></a>
</p>

### Ask for a manuscript review

Choose **Request review** and ask Codex, *“Do four weeks of October measurements support our claims about winter?”* The reviewer works on a separate local branch. **Save review** records the findings independently of the suggested edits. **Keep selected** accepts changes to the files you choose.

<p align="center">
  <a href="docs/images/features/review.webp"><img src="docs/images/features/review.webp" width="880" alt="Reviewer findings flag a claim about year-round accuracy alongside controls to save the report or accept selected files." /></a>
</p>

This README describes the current `main` branch. See the [release notes](https://github.com/beniz/codex-prism/releases/latest) for packaged versions and the [changelog](CHANGELOG.md) for recent changes.

## Quickstart

**[Download the latest release](https://github.com/beniz/codex-prism/releases/latest)** and choose your platform:

| Platform | Download | Install |
| --- | --- | --- |
| Linux x86_64 | `.deb` or `.AppImage` | Ubuntu 26.04 LTS packages; commands below. Older distributions are not guaranteed to work. |
| macOS Apple Silicon | `.dmg` | Open it and drag codex-prism into Applications. |
| Windows 10/11 x64 | `-setup.exe` | Run the installer, then launch from the Start menu. |

Packaged builds need no Node.js or Rust development toolchain. Windows installers are unsigned; macOS builds are ad-hoc signed, not notarized. On macOS, approve a blocked first launch through **System Settings → Privacy & Security → Open Anyway**.

### Linux

From your download folder, replace `VERSION` with the downloaded filename's version:

```sh
sudo apt install ./codex-prism-VERSION-linux-x86_64.deb
sudo apt install texlive-latex-extra texlive-publishers texlive-fonts-recommended \
  texlive-xetex texlive-luatex texlive-bibtex-extra biber
```

If Codex is not already installed, use the [official CLI installer](https://developers.openai.com/codex/cli):

```sh
curl -fsSL https://chatgpt.com/codex/install.sh | sh
```

Prefer a portable package? See [AppImage instructions](README_AGENTS.md#linux-installation).

### macOS

If Codex and TeX are missing, install them with [Homebrew](https://brew.sh/) using the [Codex](https://developers.openai.com/codex/cli) and [MacTeX](https://formulae.brew.sh/cask/mactex-no-gui) packages:

```sh
brew install --cask codex mactex-no-gui
```

Reopen your terminal and relaunch codex-prism after installation. Existing Codex and TeX installations can be reused.

### Windows

The installer reuses existing tools and installs missing Codex, MiKTeX, and WebView2. Missing prerequisites require internet access and Windows App Installer (`winget`). Existing tools are not upgraded. [Windows setup details](docs/releases/windows.md)

### Start writing

1. Open codex-prism and select **Connection → Sign in**.
2. Open a LaTeX project, or create one from a template.
3. Ask for an edit, inspect the PDF, then choose **Keep** or **Discard changes**.

Chats without pending changes show the latest main PDF. To resume manual source editing, wait for running chats to finish and resolve their proposals. [Saving a reviewer’s findings](docs/collaboration.md#request-a-review) lets you defer the suggested edits and keep writing.

Python environments and scientific skills are optional. You can configure them later.

Open **Keyboard shortcuts** beside the GitHub icon in the projects or workspace footer for the keys used on your platform.

Hover over an equation in the LaTeX editor to preview unsaved math with KaTeX. For project macros and package-specific output, consult the compiled PDF. Toggle previews in **Settings → Editor**.

## Everyday tools

- **LaTeX and PDF together:** syntax highlighting, search, auto-save, multi-file projects, zoom, text selection, and source/PDF navigation. Hide the code when you want to focus on writing.
- **Local compilation:** TeX Live or MiKTeX, with pdfLaTeX, XeLaTeX, LuaLaTeX, BibTeX, and Biber. Optional Auto recompilation and conservative incremental builds.
- **Plan, then edit:** native Codex Plan mode, per-project model/effort preferences, tool approvals, and conversations retained across restarts.
- **PDF export:** original quality, high quality (300 dpi), or compact (150 dpi). Optimized export uses Ghostscript and leaves the working PDF unchanged.
- **Optional research tools:** project Python environments through [uv](https://docs.astral.sh/uv/), writing guidance, and [scientific skills](https://github.com/K-Dense-AI/claude-scientific-skills).
- **Desktop conveniences:** project folders, external editor integration, and light/dark themes.

| To… | Do this |
| --- | --- |
| Set shared instructions or rename a project | Click the project title. |
| Add research material | Project settings → Data sources → Add files / Add directory / Add SSH connection / Add URL. |
| Reference a registered source | Type `@`, then Tab; use arrows and Tab/Enter to choose, Escape to close. |
| Reuse your own starter | Put it in `~/.codexprism/templates/`, then open **My Templates → Refresh**. [Template guide](README_AGENTS.md#private-templates) |
| Complete LaTeX commands and citations | Type `\footn` or `\textci` and accept with Enter or Tab. Inside `\textcite{}`, type part of a key, author, title, or year. Ctrl+Space opens suggestions and Escape closes them. |
| Navigate the document | Click an outline heading, double-click a LaTeX line, or select PDF text and choose **Navigate to source**. |
| Search the PDF | Click the PDF and press Ctrl+S or Ctrl+F (Cmd on macOS). Use Enter or Shift+Enter to move through matches and Escape to close. |
| Hide the LaTeX panel | Toggle **Code** beside **Layout**. |
| Plan before editing | Press Shift+Tab in an idle chat composer. |
| Reuse a prompt | Press Up in an empty composer; Down returns through history. |
| Save a manual recovery point | History → Save checkpoint. |

**URL sources.** Choose **Generic HTTP** for a webpage, dataset, image, or PDF. Paste the original link, including a section anchor. **Test connection** previews readable text. Codex can open public sources and follow links when its web tools are available. Choose **Service API** for an API base URL reachable from your machine. For example, name a Visdom source `training`, enter `http://localhost:8097/`, and add guidance such as “POST JSON to win_data with eid and win to read a plot.” Select the source with `@` and ask the chat to compare runs, save the underlying metrics, and add a figure. Service APIs allow GET and JSON POST within the configured base path. Use a trusted, unauthenticated service. Figures saved with Keep can be compiled offline.

### Data-source references

| Reference | Meaning |
|---|---|
| `@research:` | Use the entire registered source |
| `@research:/` | Equivalent explicit root |
| `@research:/reports/` | Use this subdirectory |
| `@research:/reports/results.pdf` | Use this file |
| `@attachments:` | Use all registered files in that group |

## Your files and privacy

Projects and document compilation stay local. Git history is shared with the configured remote only when collaboration is connected. Codex sends prompts and the content it uses to its configured AI provider. Its installed CLI manages the account and credentials.

Git commit titles can contain shortened prompts. **Include prompt in commits** adds full user prompts and is off by default. Review history before sharing it; connected projects automatically push explicit Save checkpoints and changes accepted with Keep. Autosave remains local.

Remote data sources need an already running, authenticated Codex server. Remote agents are instructed to leave sources unchanged; this is **instruction-based protection**, not a filesystem read-only guarantee. [SSH setup and limits](README_AGENTS.md#ssh-data-sources)

codex-prism supports asynchronous Git collaboration through GitHub and Gitea. Use **Connect shared project** from the project picker or workspace; **Request review** prepares findings and suggested edits on a local branch. It does not provide simultaneous live editing. See [collaboration setup](docs/collaboration.md).

## Troubleshooting

| Problem | First step |
| --- | --- |
| Codex is not found | Set its full executable path in **Connection**, then restart the app. |
| The PDF will not compile | Check the error for missing TeX packages, fonts, or a required engine. [Compilation guide](README_AGENTS.md#latex-compilation) |
| Keep reports a conflict | Use **Fix with agent**, review the repaired proposal, then Keep again. Main stays unchanged until a clean acceptance. |
| A remote source is unavailable | Check SSH access and the existing server, then **Test connection**. [Remote setup](README_AGENTS.md#ssh-data-sources) |
| You want to update the app | Download and install the latest package; updates are manual. Release assets include checksums. |

For help, [open an issue](https://github.com/beniz/codex-prism/issues) with your OS, app version, and relevant error message.

## Build from source

After installing the [development prerequisites](README_AGENTS.md#build-from-source):

```sh
git clone https://github.com/beniz/codex-prism.git
cd codex-prism
corepack pnpm install --frozen-lockfile
corepack pnpm dev:desktop
```

The default launcher disables automatic reloads; relaunch to apply code changes. See [CONTRIBUTING.md](CONTRIBUTING.md) to contribute, or [README_AGENTS.md](README_AGENTS.md) for detailed setup, architecture, tests, and releases. Coding agents should start with [AGENTS.md](AGENTS.md).

## License

[MIT](LICENSE)

## Acknowledgments

Forked from [ClaudePrism](https://github.com/delibae/claude-prism) by delibae, adapted to use Codex. ClaudePrism started from [Open Prism](https://github.com/assistant-ui/open-prism) by [assistant-ui](https://assistant-ui.com/).
