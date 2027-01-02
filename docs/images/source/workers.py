"""Writes the second animated picture: one agent leads others, after the recipe.

Run it with: python3 workers.py ../workers.svg"""
import sys
import common
from common import *

common.start(48, 'One agent leads others. You give the lead a job, and it starts two workers, each with its own files. One worker gets stuck, Relay tells the lead, and you answer. The workers check each other, an agent on a Linux PC runs the tests, and you decide what gets merged.')
END = common.END
R1, R2, R3, R4, R5, R6, R7 = .2, 8.4, 13.4, 22.0, 29.2, 35.2, 43.4

# 1. The job, in the terminal of the lead
terminal(R1, R2 - .4, CLAUDE,
    ['Start two workers. One fixes the login bug, the other adds dark mode.', 'Use this as a guide: https://github.com/nielspeter/agent-relay', '/blob/main/docs/recipes/workers.md'], 50,
    [('Bash(claude --bg --worktree fix-login --name fix-login ...)', SOFT), ('Bash(git worktree add ../dark-mode -b dark-mode ...)', SOFT), ('Bash(codex exec -C ../dark-mode -s workspace-write ...)', SOFT)])

# 2 to 7. You, the lead, the workers, and another machine
NODES = {'lead': (326, 58, CLAUDE, R2 + .1), 'fix-login': (160, 316, CLAUDE, R2 + .6), 'dark-mode': (492, 316, CODEX, R2 + 1.0), 'tests': (748, 316, CLAUDE, R5 + .9)}
YOU = (76, 102)
def mid(n): return YOU if n == 'you' else (NODES[n][0] + W / 2, NODES[n][1] + H / 2)
MSGS = [  # start, from, to, colour, lines, seconds to read
    (R2 + 1.6, 'lead', 'fix-login', BLUE, ['Fix the', 'login bug'], 1.3),
    (R2 + 1.6, 'lead', 'dark-mode', BLUE, ['Add', 'dark mode'], 1.3),
    (R3 + 1.9, 'fix-login', 'lead', AMBER, ['Relay: fix-login', 'stands still'], 1.4),
    (R3 + 4.4, 'lead', 'you', BLUE, ['fix-login', 'needs you'], 1.0),
    (R3 + 6.5, 'you', 'fix-login', GREEN, ['Yes, go on'], .8),
    (R4 + .2, 'fix-login', 'dark-mode', BLUE, ['Check my', 'change'], 1.1),
    (R4 + 2.6, 'dark-mode', 'fix-login', GREEN, ['One bug,', 'line 42'], 1.1),
    (R4 + 5.0, 'fix-login', 'dark-mode', GREEN, ['Fixed,', 'thanks'], .8),
    (R5 + 1.3, 'lead', 'tests', BLUE, ['Run the tests', 'on Linux'], 1.1),
    (R5 + 3.6, 'tests', 'lead', GREEN, ['All 212 pass'], 1.0),
    (R6 + .6, 'lead', 'you', BLUE, ['Two are ready.', 'Merge them?'], 1.5),
    (R6 + 3.4, 'you', 'lead', GREEN, ['Yes'], .6),
]
STEPS = {
    'lead': [(R2 + .3, 'working'), (R6 + 3.2, 'idle'), (R6 + 5.0, 'working'), (R7 + .3, 'idle')],
    'fix-login': [(R2 + 3.9, 'working'), (R3 + .2, 'waits for you'), (R3 + 8.3, 'working'), (R6 + .1, 'pull request'), (R6 + 5.4, 'merged')],
    'dark-mode': [(R2 + 3.9, 'working'), (R6 + .1, 'pull request'), (R6 + 5.4, 'merged')],
    'tests': [(R5 + 3.4, 'working'), (R5 + 5.4, 'idle')],
}
GONE = {'fix-login': R7 - .3, 'dark-mode': R7 - .1}
arrivals = {n: [] for n in (*NODES, 'you')}
for t0, a, b, color, lines, read in MSGS: arrivals[b].append((t0 + 2 * MOVE + read, color))

def link(a, b, at, gone=None):
    return '<path d="M%g %gL%g %g" stroke="#30363d" stroke-width="1.5">' % (*mid(a), *mid(b)) + show(at, gone or END) + '</path>'
# The picture stands in the middle first, and moves aside for the Linux PC.
add('<g>' + anim('transform', [(R5, '119 0'), (R5 + .8, '0 0')], 'animateTransform', ' type="translate"', 'ease'))
add(machine(140, 16, 550, 420, 'MacBook', R2))
add(link('you', 'lead', R2 + .3) + link('lead', 'fix-login', R2 + .9, GONE['fix-login']) + link('lead', 'dark-mode', R2 + 1.3, GONE['dark-mode'])
    + link('fix-login', 'dark-mode', R4 - .1, GONE['fix-login']))
add('</g>' + machine(728, 224, 216, 212, 'Linux PC', R5 + .8) + link('lead', 'tests', R5 + 1.0))
add('<g>' + anim('transform', [(R5, '119 0'), (R5 + .8, '0 0')], 'animateTransform', ' type="translate"', 'ease'))
add(''.join(bubble(t0, mid(a), mid(b), color, lines, read) for t0, a, b, color, lines, read in MSGS))
rings = ''.join(f'<circle cx="76" cy="102" r="44" fill="none" stroke="{c}" stroke-width="4" opacity="0">{show(t - .1, t + .5, .15)}</circle>' for t, c in arrivals['you'])
add(f'<g>{show(R2 + .1, END)}<circle cx="76" cy="102" r="44" fill="#161b22" stroke="#8b949e" stroke-opacity=".7" stroke-width="1.5"/>{rings}'
    '<circle cx="76" cy="89" r="12" fill="#e6edf3"/><path d="M52 126a24 20 0 0 1 48 0z" fill="#e6edf3"/><text x="76" y="168" class="n" text-anchor="middle">you</text></g>')
add(''.join(node(n, *v, STEPS[n], arrivals[n], GONE.get(n)) for n, v in NODES.items() if n != 'tests'))
for n in GONE:
    add(f'<text x="{mid(n)[0]:g}" y="424" class="s" text-anchor="middle" style="font-size:13px" opacity="0">own git worktree{show(R2 + 1.4, GONE[n])}</text>')
add(f'<text x="212" y="306" class="s" text-anchor="middle" style="fill:#e3b341" opacity="0">3 minutes later{show(R3 + 1.0, R3 + 2.0)}</text>')
add('</g>' + node('tests', *NODES['tests'], STEPS['tests'], arrivals['tests']))

caption(R1, R1 + 5.0, 'Give one agent a job.')
caption(R1 + 5.0, R2, 'It starts the workers.')
caption(R2, R3, 'Each worker gets its own task and its own files.')
caption(R3, R4, 'If one gets stuck, you hear about it.')
caption(R4, R5, 'They check each other.')
caption(R5, R6, 'Use your other machines too.')
caption(R6, R7, 'You decide what gets merged.')
add(f'<g>{show(R7 + .1, END)}<text x="480" y="474" class="c">One agent leads, the others work.</text><text x="480" y="502" class="s" text-anchor="middle">One of many ways to use Agent Relay</text></g>')
finish(sys.argv[1])
