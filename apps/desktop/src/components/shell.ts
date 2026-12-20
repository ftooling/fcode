// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin barrel for the modularised desktop shell.

export {
  $,
  toast,
  applyTheme,
  applyLocaleToChrome,
  setInspector,
  renderWorkspaceTabs,
  renderModelButton,
  renderModeMenu,
  renderUpdatePill,
  renderArtifactsDrawer,
  renderChat,
  renderSidePanel,
} from "./shell-chrome";
export { bindEvents } from "./shell-events";
export { bindComposerEvents, resetSlashIndex, updateMentionMenu, updateSlashMenu } from "./shell-composer";
