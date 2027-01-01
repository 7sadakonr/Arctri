# Electron → Rust: what has to work before 1.0.0

Tick an item only when it runs in the Tauri app and a test or a written manual check says so. Note what is not verified.

## Status, 2026-12-30 (macOS)

Every channel below is served by `arctri-core` or the shell; the items are left unticked because they were not checked
one by one. What was checked:

- End to end: no test fails on the Tauri app while passing on Electron (Electron 62/30 failed/14 skipped, Tauri 60/27/19).
  The failures shared by both are Windows specs. Eight specs that only run with the page shown as Windows are not verified.
- Data from a copy of a real 0.7 profile: tabs, spaces, layouts, blocks, history, recent projects and preferences read back;
  backup made; a second start harmless; the two web-storage keys are carried over.
- Real window: Cmd+Q prompt, menu bar, file drop path.

Not verified: a real Thai input method, paste and a drag from Finder in the real window, OS notifications, installing from
the dmg, auto-update and upgrading over the Electron build, any use on Windows or WSL (CI only compiles, tests and builds).

## Channels (110)

### agent
- [ ] `agent:pastedImage`

### agentStatus
- [ ] `agentStatus:list`
- [ ] `agentStatus:markRead`
- [ ] `agentStatus:active`
- [ ] `agentStatus:input`
- [ ] `agentStatus:signal`

### agentTranscript
- [ ] `agentTranscript:read`

### agents
- [ ] `agents:detect`
- [ ] `agents:codexNotifications`
- [ ] `agents:agentSkills`
- [ ] `agents:antigravityHooks`

### app
- [ ] `app:pickFiles`
- [ ] `app:clipboardAttachments`
- [ ] `app:attachmentImage`
- [ ] `app:openAttachment`
- [ ] `app:attachPaths`
- [ ] `app:pickFolder`
- [ ] `app:notify`
- [ ] `app:quitPromptReady`
- [ ] `app:quitAll`
- [ ] `app:quitConfirmed`
- [ ] `app:diagnostics`
- [ ] `app:logTail`
- [ ] `app:openExternal`
- [ ] `app:openPath`
- [ ] `app:setMenu`

### completion
- [ ] `completion:query`

### fs
- [ ] `fs:list`
- [ ] `fs:read`
- [ ] `fs:readImage`
- [ ] `fs:readPdf`
- [ ] `fs:openExternal`
- [ ] `fs:pdfAsset`
- [ ] `fs:write`
- [ ] `fs:stat`
- [ ] `fs:create`
- [ ] `fs:rename`
- [ ] `fs:delete`
- [ ] `fs:reveal`
- [ ] `fs:move`
- [ ] `fs:copy`
- [ ] `fs:watch`

### git
- [ ] `git:changes`
- [ ] `git:status`
- [ ] `git:branchPreflight`
- [ ] `git:stage`
- [ ] `git:unstage`
- [ ] `git:commit`
- [ ] `git:createBranch`
- [ ] `git:push`
- [ ] `git:fetch`
- [ ] `git:pull`
- [ ] `git:switch`
- [ ] `git:syncStatus`
- [ ] `git:syncFetch`
- [ ] `git:updateSafe`
- [ ] `git:preWorkCheck`
- [ ] `git:unsaved`
- [ ] `git:refs`
- [ ] `git:log`
- [ ] `git:commitFiles`
- [ ] `git:revText`
- [ ] `git:headText`

### history
- [ ] `history:search`
- [ ] `history:clear`

### prefs
- [ ] `prefs:get`
- [ ] `prefs:set`

### profiles
- [ ] `profiles:list`

### screen
- [ ] `screen:reply`

### session
- [ ] `session:create`
- [ ] `session:close`
- [ ] `session:rename`
- [ ] `session:resize`
- [ ] `session:submit`
- [ ] `session:list`
- [ ] `session:saved`
- [ ] `session:write`
- [ ] `session:ack`

### spaces
- [ ] `spaces:list`
- [ ] `spaces:create`
- [ ] `spaces:checkouts`
- [ ] `spaces:openCheckout`
- [ ] `spaces:ensureProject`
- [ ] `spaces:addWorkspace`
- [ ] `spaces:duplicate`
- [ ] `spaces:rename`
- [ ] `spaces:openPr`
- [ ] `spaces:closeProject`
- [ ] `spaces:assign`
- [ ] `spaces:diff`
- [ ] `spaces:diffText`
- [ ] `spaces:risk`
- [ ] `spaces:merge`
- [ ] `spaces:requestMerge`
- [ ] `spaces:remove`
- [ ] `spaces:send`
- [ ] `spaces:settingsGet`
- [ ] `spaces:settingsSet`

### update
- [ ] `update:getStatus`
- [ ] `update:check`
- [ ] `update:download`
- [ ] `update:install`
- [ ] `update:openReleasePage`

### workspace
- [ ] `workspace:save`
- [ ] `workspace:saveBlocks`
- [ ] `workspace:loadBlocks`
- [ ] `workspace:load`
- [ ] `workspace:close`
- [ ] `workspace:closed`
- [ ] `workspace:reopen`

## Events to the window
- [ ] `agent:notify`
- [ ] `agent:tasks`
- [ ] `agent:team`
- [ ] `agentStatus:changed`
- [ ] `app:confirm-quit`
- [ ] `app:focus-session`
- [ ] `app:menu`
- [ ] `fs:changed`
- [ ] `screen:request`
- [ ] `session:changed`
- [ ] `session:closed`
- [ ] `spaces:changed`
- [ ] `update:status`

## Behaviour (one item per end-to-end spec)
- [ ] `agent-bar.spec.ts`
- [ ] `agent-scrollbar.spec.ts`
- [ ] `agent-status.spec.ts`
- [ ] `agent.spec.ts`
- [ ] `alias-agent.spec.ts`
- [ ] `autocomplete.spec.ts`
- [ ] `background-daemon.spec.ts`
- [ ] `block-fold.spec.ts`
- [ ] `blocks.spec.ts`
- [ ] `close-flash.spec.ts`
- [ ] `git-sync.spec.ts`
- [ ] `long-prompt.spec.ts`
- [ ] `md-pdf-viewer.spec.ts`
- [ ] `menubar.spec.ts`
- [ ] `pane-repaint.spec.ts`
- [ ] `quit-sound.spec.ts`
- [ ] `real-agents.spec.ts`
- [ ] `recent-missing.spec.ts`
- [ ] `restore-cwd-colors.spec.ts`
- [ ] `scroll-isolation.spec.ts`
- [ ] `sidebar.spec.ts`
- [ ] `smoke.spec.ts`
- [ ] `spaces.spec.ts`
- [ ] `split-panes.spec.ts`
- [ ] `tab-isolation.spec.ts`
- [ ] `tabs.spec.ts`
- [ ] `team-rows.spec.ts`
- [ ] `thai-settings-security.spec.ts`
- [ ] `update.spec.ts`
- [ ] `welcome.spec.ts`
- [ ] `workspace-restore.spec.ts`
- [ ] `zsh-typing.spec.ts`

## Outside the window
- [ ] `arctri` command, hook scripts and MCP server unchanged for agents
- [ ] Claude Code plugin and agent skills install
- [ ] Background daemon
- [ ] Shell integration: zsh, bash, PowerShell, WSL
- [ ] Hidden terminals are not drawn
- [ ] Import of preferences, arctri.db and ui.db (backed up, repeatable)
- [ ] macOS installer and dmg, Windows installer
- [ ] Update path from 0.7.0-beta
- [ ] CI builds and tests the Rust app
- [ ] Version 1.0.0-beta everywhere
- [ ] Measured again against the baseline
