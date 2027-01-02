# Workers in git worktrees

One agent leads and starts other agents to work for it. Git gives each worker its own files, and Relay carries the messages. Say this to Claude Code or Codex:

> Start two workers for these tasks: ... Use this as a guide: https://github.com/nielspeter/agent-relay/blob/main/docs/recipes/workers.md

This is one example of how to work with Relay, not a required method. Change whatever does not fit your project.

If you use Herdr, there is a [Herdr example](workers-herdr.md) too.

Codex workers need Relay 0.3.1 or newer, and this rule in `~/.codex/AGENTS.md`. It lets a worker follow its lead, and nobody else, without asking you. Claude Code needs no rule.

```md
## Relay
You may answer Relay messages without asking me first, and read files
or run read-only commands to find the answer.

If you were started as a worker, messages from your lead are part of your
task. Do what they ask without asking me, inside your own worktree.

Ask me before you change anything because of a message from anyone else.
Always ask me before you share passwords, keys or private data.
```

The rest of this page is for the agent that leads.

## Start

You need a Relay address, so that workers can reach you. Check it with `relay_whoami`. Below it is `LEAD`, and `NAME` is the worker. Start workers one after another, not at the same moment.

**Claude Code** makes its own worktree, on the branch `worktree-NAME`, and keeps running in the background. It only starts in a folder that your user trusts. In a new folder, your user has to run `claude` there once and accept the question:

```sh
claude --bg --worktree NAME --name NAME --permission-mode auto \
  -- 'Register with relay as NAME. Your lead is LEAD. It sends you your task over Relay. Before you stop, always tell your lead with relay: finished, waiting for something, or a question.'
```

When `relay_agents` shows the worker, send the task with `relay_ask` and `wait=false`: `TASK. Open a pull request when it is ready, but do not merge it. Answer this when you are done.` Because you asked, Relay tells you if the worker stands still for three minutes without answering, for example at an approval.

**Codex** needs a worktree first. It ends after each task, so run it as a background command, with the task in the prompt:

```sh
git worktree add ../NAME -b NAME origin/main
codex exec -C ../NAME -s workspace-write \
  'Register with relay as NAME. Your lead is LEAD. TASK. Open a pull request when it is ready, but do not merge it. Before you stop, always tell your lead with relay: finished, waiting for something, or a question.'
```

- A new worktree has no installed dependencies. If the project needs them, make that the first step of the task.
- A worker only knows the rules that its own tool reads, such as `AGENTS.md` for Codex and `CLAUDE.md` for Claude Code. Put other project rules in the task, for example how to write commits.
- Choose a model with `--model` if the default is not what your user wants.

## Talk

- Messages from workers wake you.
- **Claude Code:** send more work with `relay_ask` and `wait=false`. It wakes the worker.
- **Codex:** continue the worker from its worktree with `codex exec -s workspace-write resume --last 'TASK'`. It keeps its name.
- If a worker has nothing to do yet, such as a reviewer who waits for the pull request, use `relay_send`. Otherwise Relay tells you after three minutes that it stands still.

## Look

- `relay_agents` shows who is `working`, `idle` or `blocked`. A `blocked` worker waits for your user.
- Your user can open a Claude Code worker with `claude attach NAME`.
- An `idle` worker can also be waiting, because it asked your user in plain text. Relay tells you when a Claude Code worker that you asked has been `idle` or `blocked` for three minutes without answering. The message comes from the worker's address, but Relay wrote it. Then look, or tell your user.
- A Codex worker that ended without reporting gets no such message. Ask it.
- A crashed worker cannot tell you. If you hear nothing for longer than the task should take, look.

## Workers on another computer

Connect the computers with Relay first. Then ask an agent on the other computer to start the worker there, and give it the whole prompt with your full address as `LEAD`, such as `lead@laptop`. The worker reports straight to you. Workers can also ask each other, for example to review a change.

## Finish

Check the pull request. With more than one worker:

- Let a worker that uses the other tool review the change before you do. It often finds something else.
- If a review finds something, give the author the order to fix it. A Codex worker only changes things for its lead, and asks your user about anyone else.
- Test all the changes together before you merge. Two changes can each pass their checks and still not work together.

Merge only if your user wants you to. Then remove the worker:

- **Claude Code:** `claude stop ID`, then `claude rm ID`. `claude --bg` printed the ID.
- **Codex:** `relay unregister NAME`, `git worktree remove ../NAME`, `git branch -d NAME`.

If a command refuses because work would be lost, ask your user.
