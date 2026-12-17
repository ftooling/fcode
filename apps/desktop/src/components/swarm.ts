// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Antigravity-style swarm mission control with inter-agent messages.

import type { Json } from "../lib/format";
import { escapeHtml, statusClass } from "../lib/format";
import type { AgentView, SwarmMessageView, UiState } from "../state/types";

export function swarmEvents(view: Json | null): Json[] {
  return Array.isArray(view?.events) ? view!.events : [];
}

export function swarmAgents(view: Json | null): AgentView[] {
  const agents = new Map<string, AgentView>();
  for (const event of swarmEvents(view)) {
    const kind = event.kind?.type;
    const data = event.kind?.data ?? {};
    if (kind === "agent_spawned" && data.agent_id) {
      agents.set(data.agent_id, {
        id: data.agent_id,
        role: data.role,
        model: data.model,
        state: "spawned",
        detail: "",
        worktree: data.worktree,
        ok: undefined,
        parent: data.parent,
      });
    } else if (kind === "agent_state_changed" && agents.has(data.agent_id)) {
      const agent = agents.get(data.agent_id)!;
      agent.state = data.state;
      agent.detail = data.detail ?? "";
    } else if (kind === "tool_started" && agents.has(data.agent_id)) {
      agents.get(data.agent_id)!.detail = `${data.tool ?? "tool"} · ${data.summary ?? ""}`;
    } else if (kind === "agent_completed" && agents.has(data.agent_id)) {
      const agent = agents.get(data.agent_id)!;
      agent.ok = Boolean(data.ok);
      agent.detail = data.summary ?? agent.detail;
    } else if (kind === "agent_message" && agents.has(data.from)) {
      agents.get(data.from)!.detail = data.text ?? "";
    } else if (kind === "route_changed") {
      for (const agent of agents.values()) {
        if (agent.role === "critic" && agent.model === data.from) {
          agent.model = String(data.to ?? agent.model);
          agent.detail = `route fallback · ${String(data.reason ?? "")}`;
        }
      }
    }
  }
  return [...agents.values()];
}

export function swarmMessages(view: Json | null): SwarmMessageView[] {
  const agents = new Map(swarmAgents(view).map((agent) => [agent.id, agent.role]));
  return swarmEvents(view)
    .filter((event) => event.kind?.type === "agent_message")
    .map((event) => {
      const data = event.kind?.data ?? {};
      return {
        seq: Number(event.seq ?? 0),
        from: agents.get(data.from) ?? String(data.from ?? "agent"),
        to: data.to ? agents.get(data.to) ?? String(data.to) : "all",
        text: String(data.text ?? ""),
      };
    });
}

export function swarmConflicts(view: Json | null): string[] {
  return swarmEvents(view)
    .filter((event) => event.kind?.type === "conflict_detected")
    .map((event) => String(event.kind?.data?.path ?? ""));
}

export function swarmFiles(view: Json | null): string[] {
  return [...new Set(swarmEvents(view)
    .filter((event) => event.kind?.type === "file_touched")
    .map((event) => String(event.kind?.data?.path ?? "")))];
}

export function swarmMeta(view: Json | null): Json | null {
  for (const event of [...swarmEvents(view)].reverse()) {
    if (event.kind?.type === "plan_proposed") return { plan: event.kind.data };
    if (event.kind?.type === "critic_reviewed") return { critic: event.kind.data };
  }
  return null;
}

function laneFor(role: string): string {
  if (role.includes("orchestr")) return "orchestrator";
  if (role.includes("plan")) return "planner";
  if (role.includes("critic")) return "critic";
  return "workers";
}

export function renderMissionControl(state: UiState): string {
  if (!state.swarm) {
    return `<div class="mission-empty">
      <img class="mascot mascot-dark-only" src="/fcode-mascot.svg" alt="" /><img class="mascot mascot-light-only" src="/fcode-mascot-on-light.svg" alt="" />
      <h3>Mission Control is idle</h3>
      <p>Start a swarm to watch the orchestrator, planner, critic, and workers exchange live messages and file locks.</p>
      <button class="primary-button" data-action="start-swarm">Start a swarm</button>
    </div>`;
  }
  const agents = swarmAgents(state.swarm);
  const conflicts = swarmConflicts(state.swarm);
  const files = swarmFiles(state.swarm);
  const messages = swarmMessages(state.swarm);
  const meta = swarmMeta(state.swarm);
  const plan = meta?.plan;
  const critic = meta?.critic;
  const running = agents.filter((agent) => agent.state === "running").length;
  const completed = agents.filter((agent) => agent.state === "completed").length;
  const lanes = ["orchestrator", "planner", "critic", "workers"];
  const grouped = new Map(lanes.map((lane) => [lane, agents.filter((agent) => laneFor(agent.role) === lane)]));
  return `
    <div class="mission-head">
      <div>
        <div class="mission-kicker">Mission Control</div>
        <h3>${escapeHtml(String(state.swarm.goal ?? "swarm run"))}</h3>
      </div>
      <span class="badge ${statusClass(String(state.swarm.status))}">${escapeHtml(String(state.swarm.status ?? "running"))}</span>
    </div>
    <div class="mission-meters">
      <div class="mission-meter"><span>agents</span><b>${agents.length}</b><i style="--fill:${Math.min(100, (completed / Math.max(1, agents.length)) * 100)}%"></i></div>
      <div class="mission-meter"><span>active</span><b>${running}</b><i style="--fill:${Math.min(100, (running / Math.max(1, agents.length)) * 100)}%"></i></div>
      <div class="mission-meter ${conflicts.length ? "warn" : ""}"><span>conflicts</span><b>${conflicts.length}</b><i style="--fill:${conflicts.length ? 100 : 0}%"></i></div>
    </div>
    <div class="mission-graph" aria-label="Agent topology">
      ${lanes.map((lane) => {
        const laneAgents = grouped.get(lane) ?? [];
        if (laneAgents.length === 0) return "";
        return `<div class="mission-lane">
          <div class="mission-lane-label">${lane}</div>
          <div>${laneAgents.map((agent) => `
            <details class="mission-node ${statusClass(agent.ok === false ? "failed" : agent.state)}">
              <summary class="mission-node-head">
                <span class="agent-role">${escapeHtml(agent.role)}</span>
                <span class="badge ${statusClass(agent.ok === false ? "failed" : agent.state)}">${escapeHtml(agent.ok === false ? "failed" : agent.state)}</span>
                ${agent.worktree ? `<span class="lock-badge">⚑ worktree</span>` : ""}
              </summary>
              <div class="agent-model">${escapeHtml(agent.model)}</div>
              ${agent.detail ? `<div class="agent-detail">${escapeHtml(agent.detail)}</div>` : ""}
              ${agent.worktree ? `<div class="agent-model">${escapeHtml(agent.worktree)}</div>` : ""}
              <div class="agent-detail">${messages.filter((message) => message.from === agent.role || message.to === agent.role).length} message(s)</div>
            </details>`).join("")}</div>
        </div>`;
      }).join("") || `<div class="empty">The orchestrator has not spawned agents yet.</div>`}
    </div>
    <div class="inspector-section" style="margin-top:10px">
      <h3>Agent messages · ${messages.length}</h3>
      <div class="message-stream">
        ${messages.slice(-8).map((message) => `
          <div class="agent-message">
            <div class="agent-message-head"><span class="agent-message-route">${escapeHtml(message.from)} → ${escapeHtml(message.to)}</span><span>#${message.seq}</span></div>
            <div class="agent-message-text">${escapeHtml(message.text)}</div>
          </div>`).join("") || `<div class="empty">No inter-agent messages yet.</div>`}
      </div>
    </div>
    ${plan ? `<details class="artifact-card"><summary class="artifact-head">Implementation plan <span>${plan.tasks ?? 0} tasks</span></summary><pre>${escapeHtml(JSON.stringify(plan, null, 2))}</pre></details>` : ""}
    ${critic ? `<details class="artifact-card ${critic.approved ? "" : "warn"}"><summary class="artifact-head">Critic ${critic.approved ? "approved" : "veto"}<span>cross-family review</span></summary><pre>${escapeHtml(String(critic.notes ?? ""))}</pre></details>` : ""}
    ${conflicts.length ? `<div class="inspector-section"><h3>Conflict radar</h3>${conflicts.map((path) => `<div class="conflict-card">!! ${escapeHtml(path)}</div>`).join("")}</div>` : ""}
    <div class="inspector-section">
      <h3>File locks · ${files.length}</h3>
      <div class="lock-grid">${files.map((path) => `<span class="lock-badge">⚑ ${escapeHtml(path)}</span>`).join("") || `<span class="hint">No files claimed yet.</span>`}</div>
    </div>`;
}
