"""Compare builds of Affordance: what an edit costs to check, compile and test, how large the program is, and how
fast it runs. By default three trees are compared: `main`, this branch (HEAD) and the port to Blood, a language
whose compiler was written for quick rebuilds.

    python3 tools/bench/compare_builds.py --work DIR [STEP ..]      (steps below; default: size speed)

    clean        check, development build and release build, each from nothing
    edit         the same three after an edit to one function, in layout and in the runtime
    unit         building and running the unit tests of the edited crate, after the same edits (the Rust trees)
    tests        building every test program after one edit, and running them
    size         the program's size in bytes
    speed        an agent's turn at 24k, 100k and 200k tokens, starting an agent, one render, a small fleet
    conformance  `affordance check` on one set of reference conversations, and whether the reports are the same

Each tree is exported from git into DIR at the commit its name stands for, so a run measures committed files and
leaves the checkout alone. DIR needs about 15 GB and should be on a data disk. Results are kept in DIR/results.json,
one line a measurement; `report` prints the tables of all steps run so far.

An edit is written into the body of the same function of each tree, and there are four kinds, because they cost a
compiler different amounts: a changed constant, a text formatted, a list built and sorted (code the program did not
have before), and that list taken out again. They follow each other in a fixed order, so each build starts from the
one before it, as in development.

The trees take turns within a round, and the programs of `speed` start at the same moment, so other work on the
machine falls on all of them. Tables give the median of the rounds: wall seconds, then CPU seconds, which depend less
on that other work. In the table of `speed`, a number in parentheses is the median of the ratios to the first tree
within each round. Every program a benchmark starts may use --memory-gb of address space (the conformance check 32),
and a compiler 64.

Needs `blood` in PATH or ~/.blood/bin for the Blood tree (left out if the branch or the compiler is missing), and
the reference data under ref/ for `speed` and `conformance` (docs/DEVELOPING.md)."""
import argparse, atexit, functools, hashlib, json, os, re, resource, shutil, signal, statistics, subprocess, sys, tempfile, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
STEPS = ["clean", "edit", "unit", "tests", "size", "speed", "conformance"]
KINDS = ["a changed constant", "a text formatted", "a list built and sorted", "that list removed"]
MODELS = "Qwen__Qwen3-8B,zai-org__GLM-5.3,deepseek-ai__DeepSeek-V4.1-Flash,openai__gpt-oss-20b,google__gemma-3-4b-it"

# The two functions that are edited: how its line starts in Rust and in Blood, and the statements put first in
# its body, in both languages. `{n}` is a number that is different in every build, and larger than any a test uses.
EDITS = {
    "layout": {
        "rust": ("fn resolve_size(", [
            "if self.window == Some({n}) {{ return None; }}",
            'if self.window == Some(1) {{ return Some(format!("size {n} of {{size:?}}").len()); }}',
            "if self.window == Some(1) {{ let mut v: Vec<(usize, u8, bool)> = (0..{n}).map(|i| (i * 7 % 11, i as u8, i == 0)).collect(); v.sort(); return Some(v[0].0); }}",
        ]),
        "blood": ("fn resolve_size(", [
            "if window is .Some(w) {{ if w == {n} {{ return .None }} }}",
            'if window is .Some(w) {{ if w == 1 {{ return .Some("size {n} of $w".len()) }} }}',
            "if window is .Some(w) {{ if w == 1 {{ let v: Vec<(u64, u8, bool)> = []; for i in 0..{n}u64 {{ v.push((i * 7 % 11, (i & 255).to_u8(), i == 0)) }}; v.sort_by {{ a, b => a.0.cmp(b.0) }}; return .Some(v[0].0) }} }}",
        ]),
    },
    "runtime": {
        "rust": ("fn status_value(", [
            'if state == "{n}" {{ return J::Null; }}',
            'if state == "-" {{ return J::String(format!("status {n} of {{}}", windows.len())); }}',
            'if state == "-" {{ let mut v: Vec<(usize, u8, bool)> = windows.keys().map(|k| (k.len() * 7 % {n}, k.len() as u8, k.is_empty())).collect(); v.sort(); return J::Bool(v[0].2); }}',
        ]),
        "blood": ("fn status_value(", [
            'if state == "{n}" {{ return .Null }}',
            'if state == "-" {{ return aff.json.text("status {n} of $state") }}',
            'if state == "-" {{ let v: Vec<(u64, u8, bool)> = []; for i in 0..state.len() {{ v.push((i * 7 % {n}, state.byte(i), i == 0)) }}; v.sort_by {{ a, b => a.0.cmp(b.0) }}; return .Bool(v[0].2) }}',
        ]),
    },
}


def together(commands, memory_gb, check=True):
    """Start commands at the same moment, so that other work on the machine falls on all of them, and wait for them.
    Each is (command, directory, more environment). Returns for each its wall and CPU seconds (with its children's), the
    largest process in MB and its exit status, and its output."""
    def limit():
        os.setsid()
        resource.setrlimit(resource.RLIMIT_AS, (memory_gb << 30, memory_gb << 30))
    started, running, ended = time.time(), {}, {}
    try:
        for i, (command, cwd, env) in enumerate(commands):
            with open(args.work / f"output{i}.txt", "wb") as f:
                p = subprocess.Popen([str(c) for c in command], cwd=cwd, stdout=f, stderr=subprocess.STDOUT, preexec_fn=limit,
                                     env={**base_env(), **env})
            running[p.pid] = i, p
        while running:
            pid, status, usage = os.wait4(-1, 0)
            i, p = running.pop(pid)
            p.returncode = os.waitstatus_to_exitcode(status)
            ended[i] = {"wall": round(time.time() - started, 2), "cpu": round(usage.ru_utime + usage.ru_stime, 2),
                        "peak_mb": usage.ru_maxrss // 1024, "exit": p.returncode}, (args.work / f"output{i}.txt").read_text(errors="replace")
            if check and p.returncode != 0:
                command, cwd, _ = commands[i]
                sys.exit(f"{' '.join(map(str, command))} failed with status {p.returncode} in {cwd}:\n{ended[i][1][-3000:]}")
    finally:
        for pid in running:
            os.killpg(pid, signal.SIGKILL)
    return [ended[i] for i in range(len(commands))]


def run(command, cwd, memory_gb, env=None, check=True):
    """The same for one command."""
    return together([(command, cwd, env or {})], memory_gb, check)[0]


@functools.cache
def base_env():
    """The caller's environment without what would change how a tree is built."""
    env = {k: v for k, v in os.environ.items() if not re.match(r"CARGO_(PROFILE|TARGET|BUILD|INCREMENTAL|ENCODED)|RUSTFLAGS|RUSTC_|BLOOD_|AFFORDANCE_", k)}
    # Temporary files stay in DIR, but tests put Unix sockets among them, whose paths may have only 107 characters. So
    # the programs get that directory by a short link.
    tmp, short = args.work / "tmp", Path(tempfile.mkdtemp(prefix="compare-", dir="/tmp"))
    atexit.register(shutil.rmtree, short)
    tmp.mkdir(exist_ok=True)
    (short / "t").symlink_to(tmp)
    env |= {"CARGO_BUILD_JOBS": str(args.jobs), "BLOOD_JOBS": str(args.jobs), "TMPDIR": str(short / "t"),
            "BLOOD_CACHE_DIR": str(args.work / "blood-cache"), "PATH": f"{env['PATH']}:{Path.home() / '.blood/bin'}"}
    return env


def record(step, what, tree, measured, **more):
    row = {"step": step, "what": what, "tree": tree.name, "commit": tree.commit[:9], "load": round(os.getloadavg()[0]), **measured, **more}
    with open(args.work / "results.json", "a") as f:
        f.write(json.dumps(row) + "\n")
    print(f"{step:12} {what:44} {tree.name:10} " + "  ".join(f"{k} {v}" for k, v in row.items() if k not in ("step", "what", "tree", "commit")), flush=True)


class Tree:
    """One exported source tree, and how it is checked, built and tested."""
    def __init__(self, name, ref):
        self.name = name
        self.commit = subprocess.run(["git", "rev-parse", ref], cwd=ROOT, capture_output=True, text=True, check=True).stdout.strip()
        self.root = args.work / "trees" / name
        self.targets = args.work / "targets" / name
        self.targets.mkdir(parents=True, exist_ok=True)
        stamp = args.work / "trees" / f"{name}.commit"
        if not stamp.exists() or stamp.read_text() != self.commit:
            shutil.rmtree(self.root, ignore_errors=True)
            self.root.mkdir(parents=True)
            archive = subprocess.Popen(["git", "archive", self.commit], cwd=ROOT, stdout=subprocess.PIPE)
            subprocess.run(["tar", "-x", "-C", self.root], stdin=archive.stdout, check=True)
            if archive.wait() != 0:
                sys.exit(f"git could not export {self.commit}")
            for data in ["tokenizers", "models", "out"]:
                if (args.ref / data).exists():
                    (self.root / "ref" / data).symlink_to((args.ref / data).resolve())
            stamp.write_text(self.commit)

    def place(self, where):
        """The file and the line of the function that is edited."""
        start, statements = EDITS[where][self.language]
        found = [(f, i) for f in sorted(self.sources()) for i, line in enumerate(f.read_text().split("\n"))
                 if start in line and line.endswith("{")]
        if len(found) != 1:
            sys.exit(f"{self.name}: expected one definition of `{start}..)`, found {len(found)}")
        return found[0], statements

    @functools.cache
    def original(self, where):
        """The same, with the file's text in git: a run that was interrupted may have left an edit in it."""
        (file, line), statements = self.place(where)
        text = subprocess.run(["git", "show", f"{self.commit}:{file.relative_to(self.root)}"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
        return file, line, text, statements

    def edit(self, where, kind, n):
        file, line, text, statements = self.original(where)
        lines = text.split("\n")
        lines.insert(line + 1, statements[kind % 3].format(n=n))
        file.write_text("\n".join(lines))

    def restore(self, where):
        file, _, text, _ = self.original(where)
        if file.read_text() != text:
            file.write_text(text)


class Cargo(Tree):
    language = "rust"

    def __init__(self, name, ref):
        super().__init__(name, ref)
        # The benchmarks are programs of a package of their own, or examples.
        tools = self.root / "tools/Cargo.toml"
        self.benches = ["-p", "affordance", "-p", "affordance-tools"] if tools.exists() else []
        self.bench_kind, self.bench_dir = ("--bin", "") if tools.exists() else ("--example", "examples/")
        self.profiles = ["release"] + (["dist"] if "[profile.dist]" in (self.root / "Cargo.toml").read_text() else [])

    def sources(self):
        return [f for d in ("src", "crates") for f in (self.root / d).rglob("*.rs")]

    def command(self, what):
        return {"check": ["cargo", "check", "--offline"], "development build": ["cargo", "build", "--offline", "--bin", "affordance"],
                "release build": ["cargo", "build", "--offline", "--release", "--bin", "affordance"],
                "dist build": ["cargo", "build", "--offline", "--profile", "dist", "--bin", "affordance"],
                "test build (release)": ["cargo", "test", "--offline", "--release", "--no-run"],
                "test build (ci)": ["cargo", "test", "--offline", "--profile", "ci", "--no-run"]}[what]

    def cargo(self, command, target, check=True):
        """Run a command that builds in the directory `target`. A build that is stopped can leave old code for the next one
        to use (Cargo.toml, `[profile.release]`), so what it left is deleted first."""
        unfinished = self.targets / f"{target}.unfinished"
        if unfinished.exists():
            self.clean(target)
        unfinished.touch()
        ran = run(command, self.root, 64, {"CARGO_TARGET_DIR": str(self.targets / target)}, check)
        unfinished.unlink()
        return ran

    def build(self, what, target="edits"):
        return self.cargo(self.command(what), target)[0]

    def clean(self, target):
        shutil.rmtree(self.targets / target, ignore_errors=True)

    def test(self, command):
        # Test programs start hundreds of threads that reserve address space, so they get the compiler's limit.
        took, text = self.cargo([*command, "--", f"--test-threads={args.jobs}"], "edits", check=False)
        counts = [tuple(map(int, m)) for m in re.findall(r"^test result: \w+\. (\d+) passed; (\d+) failed", text, re.M)]
        if not counts:
            sys.exit(f"`cargo test` ran no tests:\n{text[-3000:]}")
        return took | {"passed": sum(c[0] for c in counts), "failed": sum(c[1] for c in counts)}

    def unit_tests(self, where):
        """Those of the crate that is edited: on a tree that is one crate, all of them."""
        file = self.original(where)[0].relative_to(self.root)
        crate = ["-p", f"affordance-{file.parts[1]}"] if file.parts[0] == "crates" else []
        return self.test(["cargo", "test", "--offline", "--profile", "ci", "--lib", *crate])

    def programs(self):
        """The command and the benchmark programs of each optimized profile: {label: {program: path}}."""
        out = {}
        for profile in self.profiles:
            bins = [x for b in ("turn_bench", "boot_bench", "fleet_bench") for x in (self.bench_kind, b)]
            self.cargo(["cargo", "build", "--offline", "--profile", profile, *self.benches, "--bin", "affordance", *bins], "programs")
            d = self.targets / "programs" / profile
            label = self.name if profile == "release" else f"{self.name}, {profile}"
            out[label] = {"tree": self, "affordance": [d / "affordance"], **{b: [d / f"{self.bench_dir}{b}"] for b in ("turn_bench", "boot_bench", "fleet_bench")}}
        return out


class Blood(Tree):
    language = "blood"

    def __init__(self, name, ref):
        super().__init__(name, ref)
        self.workspace = self.root / "blood"
        run(["blood", "pkg", "fetch"], self.workspace, 64)

    def sources(self):
        # The compiler keeps a directory of its own there, named `.blood`.
        return [f for f in self.workspace.rglob("*.blood") if ".blood" not in f.relative_to(self.workspace).parts]

    def build(self, what, target="edits"):
        db = ["blood", "--db", self.targets / target]
        out = self.targets / f"{target}.program"
        command, cwd = {"check": ([*db, "check"], self.workspace),
                        "development build": ([*db, "build", "--dev", "-o", out], self.workspace / "cli"),
                        "release build": ([*db, "build", "--opt", "3", "-o", out], self.workspace / "cli")}[what]
        return run(command, cwd, 64)[0]

    def clean(self, target):
        shutil.rmtree(self.targets / target, ignore_errors=True)
        # What the compiler keeps outside the store, except the downloaded packages.
        for kept in (args.work / "blood-cache").glob("*"):
            if kept.name != "pkgs":
                shutil.rmtree(kept) if kept.is_dir() else kept.unlink()

    def test(self):
        took, text = run(["blood", "--db", self.targets / "edits", "test"], self.workspace, 64, check=False)
        summary = re.search(r"\bpassed=(\d+) failed=(\d+)", text)
        if not summary:
            sys.exit(f"`blood test` printed no summary:\n{text[-3000:]}")
        return took | {"passed": int(summary[1]), "failed": int(summary[2])}

    def programs(self):
        self.build("release build", "programs")
        bare, final = self.targets / "programs.program", self.targets / "affordance"
        run([bare, "bundle", final], self.root, args.memory_gb, {"AFFORDANCE_ROOT": str(self.root)})
        return {self.name: {"tree": self, "affordance": [final], "turn_bench": [final, "turn-bench"], "boot_bench": [final, "boot-bench"]}}


def clean(trees):
    for what in ["check", "development build", "release build", "dist build"]:
        for tree in trees:
            if what == "dist build" and "dist" not in getattr(tree, "profiles", []):
                continue
            tree.clean("clean")
            record("clean", what, tree, tree.build(what, "clean"))
            tree.clean("clean")


def edited(trees, what, step, build=lambda tree, what, where: tree.build(what), after=lambda tree: None):
    """Every kind of edit in both places, `args.rounds` times, each tree's builds starting from its last one; `after`
    once the first is built."""
    n = 910_000
    for where in EDITS:
        try:
            for tree in trees:
                tree.edit(where, 0, n)
                build(tree, what, where)
            for r in range(args.rounds):
                for k, kind in enumerate(KINDS):
                    for tree in trees:
                        n += 1
                        tree.edit(where, k, n)
                        record(step, f"{what}, {where}, {kind}", tree, build(tree, what, where))
                        if where == "layout" and k == r == 0:
                            after(tree)
        finally:
            for tree in trees:
                tree.restore(where)


def edit(trees):
    for what in ["check", "development build", "release build"]:
        edited(trees, what, "edit")


def unit(trees):
    edited([t for t in trees if isinstance(t, Cargo)], "the crate's unit tests", "unit", build=lambda tree, _, where: tree.unit_tests(where))


def tests(trees):
    for what in ["test build (release)", "test build (ci)"]:
        edited([t for t in trees if isinstance(t, Cargo)], what, "tests",
               after=lambda tree: record("tests", f"running the tests {what.split()[-1]}", tree, tree.test(tree.command(what)[:-1])))
    for tree in trees:
        if isinstance(tree, Blood):
            for where in EDITS:
                for k in range(2):
                    tree.edit(where, 0, 920_000 + k)
                    record("tests", f"{'warm-up' if k == 0 else 'building and running the tests'}, {where}", tree, tree.test())
                tree.restore(where)


def all_programs(trees):
    return {label: p for tree in trees for label, p in tree.programs().items()}


class Labelled:
    """A tree under the name of one of its programs, for `record`."""
    def __init__(self, label, tree):
        self.name, self.commit = label, tree.commit


def size(trees):
    for label, p in all_programs(trees).items():
        record("size", "the command, with its library and tokenizer", Labelled(label, p["tree"]), {"bytes": p["affordance"][0].stat().st_size})


def last_json(text):
    return json.loads([line for line in text.splitlines() if line.startswith("{")][-1])


def speed(trees):
    programs = all_programs(trees)

    def each(program, *arguments, env={}):
        """Run one program of every tree at the same moment: for each its label, what it took and its output."""
        having = {label: p for label, p in programs.items() if program in p}
        ran = together([([*p[program], *(a(label) if callable(a) else a for a in arguments)], p["tree"].root, {"AFFORDANCE_ROOT": str(p["tree"].root), **env})
                        for label, p in having.items()], args.memory_gb)
        return [(Labelled(label, p["tree"]), took, text) for (label, p), (took, text) in zip(having.items(), ran)]

    for _ in range(args.rounds):
        for to, took, text in each("turn_bench", "deepseek_v41", "24,100,200"):
            for row in last_json(text)["rows"]:
                record("speed", f"a turn at {row['target_tokens'] // 1000}k tokens (ms)", to, {"value": row["turn_ms_median"]})
            record("speed", "that session: CPU (s)", to, {"value": took["cpu"]})
        for to, took, text in each("boot_bench", "deepseek_v41", "256", "1"):
            record("speed", "starting an agent (ms)", to, {"value": last_json(text)["boot_ms_median"]})
            record("speed", "256 agents on one thread: peak memory (MB)", to, {"value": took["peak_mb"]})
        for to, _, _ in each("affordance", "bench", "--only", MODELS, "--output", lambda label: args.work / f"bench {label}.json"):
            cases = [c for m in json.loads((args.work / f"bench {to.name}.json").read_text()).values() for c in m["cases"].values()]
            for name, key in (("the first render of a prompt (us)", "cold_ns"), ("the render of its next turn (us)", "incr_ns")):
                record("speed", name, to, {"value": round(sum(c[key] for c in cases) / len(cases) / 1000, 1)})
        for to, _, text in each("fleet_bench", "16", "88", "4"):
            record("speed", "16 agents to 88k tokens: CPU per turn (ms)", to, {"value": last_json(text)["cpu_ms_per_turn"]})
    # The prompts themselves, by hash: once, untimed.
    prompts = set()
    for to, _, text in each("turn_bench", "deepseek_v41", "24,100,200", env={"AFFORDANCE_PROMPT_HASHES": "1"}):
        hashes = re.findall(r"\b[0-9a-f]{64}\b", text)
        prompts.add(tuple(hashes))
        record("speed", "the session's prompts: how many, and a hash", to, {"prompts": len(hashes), "hash": hashlib.sha256("\n".join(hashes).encode()).hexdigest()[:16]})
    if len(prompts) != 1:
        sys.exit("the programs did not send the same prompts")


def conformance(trees):
    """The check, 200 models at a time: the Rust program keeps each tokenizer it loads, about 100 MB."""
    reports = {}
    for label, p in all_programs(trees).items():
        tree = p["tree"]
        models = [m for m in json.loads((tree.root / "views/index.json").read_text()) if not m.startswith("_")]
        took, counts, rows = {"wall": 0, "cpu": 0, "peak_mb": 0}, {}, {}
        for i in range(0, len(models), 200):
            part, text = run([*p["affordance"], "check", "--set", args.set, "--threads", args.jobs, "--only", ",".join(models[i:i + 200])],
                             tree.root, 32, {"AFFORDANCE_ROOT": str(tree.root)})
            took = {"wall": round(took["wall"] + part["wall"], 2), "cpu": round(took["cpu"] + part["cpu"], 2), "peak_mb": max(took["peak_mb"], part["peak_mb"])}
            total = re.search(r"^TOTAL.*$", text, re.M).group(0)
            for name, n in re.findall(r"(exact|mismatch|unexpected-error|missing-error) (\d+)", total):
                counts[name] = counts.get(name, 0) + int(n)
            rows |= json.loads((tree.root / f"target/conformance/check_{args.set}_selected.json").read_text())
        reports[label] = json.dumps(rows, sort_keys=True)
        record("conformance", f"set {args.set}, {len(models)} models, {args.jobs} threads", Labelled(label, tree), took,
               counts=counts, report=hashlib.sha256(reports[label].encode()).hexdigest()[:16])
    if len(set(reports.values())) != 1:
        sys.exit("the programs' conformance reports differ")


def report():
    """The medians of all measurements in results.json, a table for each step."""
    results = args.work / "results.json"
    if not results.exists():
        sys.exit(f"{args.work} holds no results yet: name a step to run")
    rows = [json.loads(line) for line in results.read_text().splitlines()]
    for step in STEPS:
        mine = [r for r in rows if r["step"] == step and not r["what"].startswith("warm-up")]
        names = list(dict.fromkeys(r["tree"] for r in mine))
        if not mine:
            continue
        loads = [r["load"] for r in mine]
        print(f"\n{step} (load average {min(loads)} to {max(loads)})\n\n| | {' | '.join(names)} |\n{'|---' * (len(names) + 1)}|")
        for what in dict.fromkeys(r["what"] for r in mine):
            cells, first = [], None
            for name in names:
                own = [r for r in mine if r["what"] == what and r["tree"] == name]
                # A tree measured again at another commit counts by its last one.
                own = [r for r in own if r["commit"] == own[-1]["commit"]]
                first = first or own
                if not own:
                    cells.append("")
                elif "wall" in own[0]:
                    last, result = own[-1], ""
                    if "passed" in last:
                        result = f", {last['passed']} passed, {last['failed']} failed"
                    elif "counts" in last:
                        other = sum(n for name, n in last["counts"].items() if name != "exact")
                        result = f", {last['counts']['exact']:,} exact, {other:,} not, {last['peak_mb']:,} MB at most"
                    cells.append(f"{statistics.median(r['wall'] for r in own):.1f} s / {statistics.median(r['cpu'] for r in own):.0f} s CPU{result}")
                elif "value" in own[0]:
                    ratio = f" ({statistics.median(r['value'] / f['value'] for r, f in zip(own, first)):.2f})" if own is not first and len(own) == len(first) else ""
                    cells.append(f"{statistics.median(r['value'] for r in own):.2f}{ratio}")
                else:
                    cells.append(" ".join(f"{v:,}" if isinstance(v, int) else str(v) for k, v in own[-1].items() if k in ("bytes", "prompts", "hash")))
            print(f"| {what} | " + " | ".join(cells) + " |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("steps", nargs="*", metavar="STEP", help=", ".join([*STEPS, "report"]))
    parser.add_argument("--work", type=Path, required=True, help="directory for the trees, builds and results")
    parser.add_argument("--rounds", type=int, default=3, help="how often each edit and benchmark is measured (3)")
    parser.add_argument("--jobs", type=int, default=8, help="compiler jobs and test threads (8)")
    parser.add_argument("--memory-gb", type=int, default=16, help="address space of each benchmark program (16)")
    parser.add_argument("--set", default="dev", help="the conformance set to check (dev)")
    parser.add_argument("--ref", type=Path, default=ROOT / "ref", help="the reference data (ref/)")
    parser.add_argument("--trees", default="main=main,workspace=HEAD,blood=spike/blood-rewrite", help="names and commits; one named blood is built with Blood")
    args = parser.parse_args()
    args.work = args.work.resolve()
    args.work.mkdir(parents=True, exist_ok=True)
    unknown = set(args.steps) - {*STEPS, "report"}
    if unknown:
        parser.error(f"unknown step {', '.join(sorted(unknown))}: the steps are {', '.join([*STEPS, 'report'])}")
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("stopped"))  # So that what it runs is stopped too.
    chosen = [s for s in args.steps or ["size", "speed"] if s != "report"]
    if chosen:
        trees = []
        for spec in args.trees.split(","):
            tree_name, ref = spec.split("=")
            known = subprocess.run(["git", "rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}"], cwd=ROOT, stdout=subprocess.DEVNULL).returncode == 0
            if tree_name == "blood" and not (known and shutil.which("blood", path=base_env()["PATH"])):
                print(f"the Blood tree is left out: {'blood is not installed' if known else f'{ref} is not a commit here'}", file=sys.stderr)
                continue
            if not known:
                parser.error(f"{ref} is not a commit here")
            trees.append((Blood if tree_name == "blood" else Cargo)(tree_name, ref))
        for tree in trees:
            for where in EDITS:
                tree.restore(where)
        for step in chosen:
            {"clean": clean, "edit": edit, "unit": unit, "tests": tests, "size": size, "speed": speed, "conformance": conformance}[step](trees)
    report()
