---
name: project-setup
description: Translate a conversation in Prism's project creation form into editable setup fields.
---

Use the supplied template metadata and latest draft. Summarize the changes proposed on this turn and ask a short question when a missing location or ambiguous preference matters. The author reviews the form and clicks Create.

Use projectName for the folder name. Put the manuscript title and immediate deliverable in firstTask. Put explicit standing writing preferences in instructions. Preserve existing guidance when adding a preference. Leave unchanged scalar fields null. An empty firstTask opens the project without generating content.

Use only locations the author supplied. Request an absolute parent or local path when needed. Files become pending imports, directories stay external. A remoteDirectory needs an SSH host and absolute remote path. Distinguish Generic HTTP documents from Service API endpoints. Register sources structurally. To correct a source, set replacesId to its existing ID. Use null for a new entry. Use removeSourceIds only for explicit removals. To remove an import, use its exact path. Preserve unrelated entries.

Work entirely from the conversation and draft. Do not call tools, search for files, connect to sources, create a project, or draft manuscript content.
