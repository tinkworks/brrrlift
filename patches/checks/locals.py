"""Compares what a debugger shows of locals.rs's variables on LLVM's build and on the Cranelift backend's: locals.sh
runs it on their transcripts. A value the backend's build shows must be one LLVM's shows at the same place, or the
debugger must say that there is none.

  locals.py stops <locals.rs> <llvm transcript> <clif transcript>   also what the comments in locals.rs ask for
  locals.py steps <locals.rs> <llvm transcript> <clif transcript>   lines stepped through, where both stop at them
  locals.py addresses <locals.rs> <llvm transcript> <clif transcript>   where captured variables without a size are

The next three are for an optimized build on the backend. LLVM's is unoptimized in each: that shows what a variable holds.

  locals.py optimized-stops <locals.rs> <llvm transcript> <clif transcript>   what has no value has none there either
  locals.py optimized-asked <optimized.rs> <llvm transcript> <clif transcript>   also what the comments ask for
  locals.py instructions <optimized.rs> <llvm transcript> <clif transcript>   at every instruction

The last two are for generic functions of a dependency, in a build without optimizations. LLVM's has none in the dependency either.

  locals.py dependency-optimized <dependency.rs> <llvm transcript> <clif transcript>   also what the comments ask for
  locals.py dependency <dependency.rs> <llvm transcript> <clif transcript>   what isn't shown there only for `-O` has a value
"""

import difflib
import os
import re
import sys

# gdb's words first, then lldb's.
NONE = ("<optimized out>", "<variable not available>", "<no location", "<register ")
FRAME = re.compile(r"^(?:frame )?#\d+:? +(?:0x\w+ (?:in )?)?(?:\S+`)?(.*?)(?: ?\(.*\))? at (?:\S*/)?(\w+\.rs):(\d+)")
# lldb's `(type) name = value` or gdb's `name = value`. More lines of the value follow it.
VARIABLE = re.compile(r"^(?:(\(.*?\)) )?([a-z_]\w*) = (.*)")
NO_NAME = re.compile(r"^\(.*?\)  = ")
# gdb's words for an enum that has none: its pretty printer reads the tag without asking.
NO_ENUM = re.compile(r"^<error reading variable \w+ \(Cannot access memory at address 0x0\)>")
# lldb shows one variant of a coroutine whatever state it is in, so also memory that holds nothing yet or no longer. gdb
# shows the state's, and names no types here.
COROUTINE = re.compile(r"\{(?:async|coroutine|gen)\w*_env#")
# What lldb has in the place of a variable it can't read: it doesn't say which.
UNREADABLE = "error: "
# What lldb says once about a file's debug info, wherever it reads it first; `llvm-dwarfdump --verify` checks that.
ABOUT_FILE = re.compile(r"^error: \S+ 0x[0-9a-f]+: ")


def read(path, source):
    """The stops in `source` in a transcript, as `(function, line, {(name, type, which of that name): value})`. The key `None` is
    there if the debugger couldn't read a variable."""
    stops, place, values = [], None, None
    with open(path, errors="replace") as transcript:
        for line in transcript:
            line = line.rstrip("\n")
            if line.startswith("warning: This version of LLDB has no plugin"):
                continue  # Xcode's lldb says so once, at a moment of its own.
            frame = FRAME.match(line.strip())
            if frame:
                place = (last_name(frame[1]), int(frame[3])) if frame[2] == source else None
                values = None
            elif line == "==variables" or line.startswith("(lldb) frame variable"):
                values = []
                if place:
                    stops.append((*place, values))
                place = None  # The next stop names its own: after the program's end there is none.
            elif line == "==end" or line.startswith("(lldb)") or values is None:
                values = None
            elif line.startswith("*** Some of the displayed variables have more members") or ABOUT_FILE.match(line):
                continue  # The first is said once too, after the first such variables.
            elif line.startswith(UNREADABLE):
                values.append([None, None, line])
            elif variable := VARIABLE.match(line):
                values.append([variable[2], variable[1], variable[3]])
            elif NO_NAME.match(line) or line in ("No locals.", "No arguments."):
                continue
            elif values and line:
                values[-1][2] += "\n" + line
    return [(function, line, numbered(values)) for function, line, values in stops]


def last_name(function):
    """`add` of `locals::Counter::add`. gdb has `locals::{impl#2}::add` for it on the backend's build, whose debug info
    names the impl block and not its type."""
    while (shorter := re.sub(r"<[^<>]*>", "", function)) != function:
        function = shorter
    return function.rstrip(":").rpartition("::")[2]


def numbered(values):
    found = {}
    for name, kind, value in values:
        if name is None:
            found[None] = value
            continue
        which = sum(1 for other in found if other and other[:2] == (name, kind))
        # Addresses differ between the builds.
        found[name, kind, which] = re.sub(r"0x[0-9a-f]{5,}", "0x_", value)
    return found


class Comparison:
    def __init__(self, optimized):
        self.optimized = optimized
        # The values LLVM's build shows anywhere, as `(function, name, type, value)`: only `steps` fills it, only in lldb.
        self.elsewhere = set()
        self.same = self.none = self.alone = self.coroutines = self.unreadable = 0
        self.errors = []

    def error(self, function, line, text):
        self.errors.append(f"{function}, line {line}: {text}")

    def compare(self, function, line, llvm, clif):
        """`llvm` has the values of each stop at this place."""
        for key, value in clif.items():
            if key is None:
                self.error(function, line, f"a variable can't be read on the backend: {value}")
                continue
            name = key[0]
            theirs = [stop[key] for stop in llvm if key in stop]
            if value.startswith(NONE) or self.optimized and NO_ENUM.match(value):
                self.none += 1
            elif value in theirs:
                self.same += 1
            elif not theirs and any(None in stop for stop in llvm):
                self.unreadable += 1
            # Stepping in lldb, the backend's may stop at a line once more than LLVM's, where a variable already is in
            # scope: then with a value it has on LLVM at another stop. gdb, which gives no types, has no such stop.
            elif all(other.startswith(NONE) for other in theirs) and (theirs or (function, *key[:2], value) in self.elsewhere):
                self.alone += 1
                print(f"only on the backend: {function}, line {line}: {name} = {value.splitlines()[0]}")
            elif theirs and COROUTINE.search(key[1] or ""):
                self.coroutines += 1
            else:
                self.error(function, line, f"{name} is {value} on the backend, {list(dict.fromkeys(theirs))} on LLVM")


def stops(source, llvm, clif, result, all_asked=True, optimized_dependency=True):
    """Without `all_asked`, only what the comments say has no value. `?name` has none if the dependency is optimized, and its
    value if it isn't; `!name` is only asked for in the first."""
    lines = open(source).read().splitlines()
    asked = 0
    # LLVM's debug info has frames for calls that rustc inlined, so a caller may be further out there. Every place
    # that asks for something must be on both.
    places = [[stop[:2] for stop in build] for build in (llvm, clif)]
    matcher = difflib.SequenceMatcher(None, *places, autojunk=False)
    for kind, i, j, k, m in matcher.get_opcodes():
        for build, (function, line) in [("LLVM", at) for at in places[0][i:j]] + [("the backend", at) for at in places[1][k:m]]:
            if kind != "equal" and all_asked and "//" in lines[line - 1]:
                result.error(function, line, f"only {build} stops here")
            elif kind != "equal":
                print(f"only on {build}: a frame of {function}, line {line}")
    pairs = [(llvm[i + n], clif[k + n]) for i, k, length in matcher.get_matching_blocks() for n in range(length)]
    for (function, line, theirs), (_, _, ours) in pairs:
        result.compare(function, line, [theirs], ours)
        named, named_ours = (sorted(key for key in build if key) for build in (theirs, ours))
        # MIR optimizations leave out some variables.
        if not result.optimized and None not in theirs and [key[0] for key in named] != [key[0] for key in named_ours]:
            result.error(function, line, f"variables {named_ours} on the backend, {named} on LLVM")
        for name in lines[line - 1].partition("//")[2].split():
            if not all_asked and not name.startswith("!") or not optimized_dependency and name.startswith("!"):
                continue
            hidden = name.startswith("!") or optimized_dependency and name.startswith("?")
            asked += 1
            values = [value for key, value in ours.items() if key and key[0] == name.lstrip("!?")]
            shown = [value for value in values if not value.startswith(NONE)]
            if not values and not all_asked:
                continue
            if not values or bool(shown) == hidden:
                result.error(function, line, f"`{name}` is asked for, the backend's is {values}")
    for line, text in enumerate(lines, 1):
        if re.search(r"\bstop\(\)[;,] // ", text) and not any(stop[1] == line for stop in clif):
            result.errors.append(f"line {line}: never stopped there")
    return asked


def steps(llvm, clif, result):
    def lines(stops):
        joined = []
        for function, line, values in stops:
            if joined and joined[-1][0] == (function, line):
                joined[-1][1].append(values)
            else:
                joined.append(((function, line), [values]))
        return joined

    result.elsewhere = {
        (function, *key[:2], value) for function, _, stop in llvm for key, value in stop.items() if key and key[1]
    }
    # LLVM's code goes back to some lines the backend's doesn't.
    llvm, clif = lines(llvm), lines(clif)
    matcher = difflib.SequenceMatcher(None, [at for at, _ in llvm], [at for at, _ in clif], autojunk=False)
    pairs = [(i + n, k + n) for i, k, length in matcher.get_matching_blocks() for n in range(length)]
    # LLVM's may also step into a call there that the backend's doesn't, and come back to the line with more variables:
    # what it shows there anywhere between the places before and after that both stop at.
    ends = [-1, *(theirs for theirs, _ in pairs), len(llvm)]
    for before, after, (_, ours) in zip(ends, ends[2:], pairs):
        at, stops_here = clif[ours]
        values = [stop for place, stops in llvm[before + 1 : after] if place == at for stop in stops]
        for stop in stops_here:
            result.compare(*at, values, stop)
    return len(pairs)


def instructions(llvm, clif, result):
    """Every value the backend's build shows at a line must be one that LLVM's has at an instruction of that line, or where
    it goes from there: the instruction that assigns a variable needn't be the line's last."""
    at = {}
    for number, (function, line, values) in enumerate(llvm):
        after = [stop[2] for stop in llvm[number + 1 : number + 2] if stop[0] == function]
        at.setdefault((function, line), []).extend([values, *after])
    shown = {(function, key, value) for function, _, values in llvm for key, value in values.items() if key}
    compared, sooner = 0, {}
    for function, line, values in clif:
        if theirs := at.get((function, line)):
            compared += 1
            known = {}
            for key, value in values.items():
                none = value.startswith(NONE) or NO_ENUM.match(value)
                if key is None or none or any(key in stop for stop in theirs):
                    known[key] = value
                # A scope can start sooner on the backend: then with a value the variable has on LLVM at another line.
                elif (function, key, value) in shown:
                    result.alone += 1
                    sooner[f"{function}, line {line}: {key[0]} = {value.splitlines()[0]}"] = None
                else:
                    result.error(function, line, f"{key[0]} is {value} on the backend, and never on LLVM, which has none here")
            result.compare(function, line, theirs, known)
    for text in sooner:
        print(f"only on the backend: {text}")
    return compared


def addresses(source, llvm, clif):
    """A `str` is only an address to gdb, and a `dyn` nothing to either debugger, so that the values are the same says
    little about them. Here the variable's address must be the one the program passed to `is_at`."""
    calls = len(re.findall(r"^\s+is_at\(", open(source).read(), re.MULTILINE))
    errors = []
    for build, path in (("LLVM", llvm), ("the backend", clif)):
        found, marker = [], None
        with open(path, errors="replace") as transcript:
            for line in transcript:
                if line.startswith(("==passed ", "==shown ")):
                    marker = line.split()
                    found.append([*marker, None])
                elif line.startswith("==end"):
                    marker = None
                elif marker and found[-1][2] is None and (address := re.search(r"\b0x[0-9a-f]+", line)):
                    found[-1][2] = int(address[0], 16)
        if calls == 0 or len(found) != 2 * calls:
            errors.append(f"{len(found) / 2:g} addresses on {build}, {calls} calls of `is_at`")
        for number, ((_, name, passed), (_, _, shown)) in enumerate(zip(found[::2], found[1::2]), 1):
            if not passed or passed != shown:
                errors.append(f"call {number} of `is_at`: `{name}` is at {passed and hex(passed)}, {build} has {shown and hex(shown)}")
    for error in errors:
        print(f"::error::{error}")
    print(f"addresses: {calls} captured variables, {len(errors)} errors")
    return bool(errors)


def main():
    mode, source, llvm, clif = sys.argv[1:]
    if mode == "addresses":
        sys.exit(addresses(source, llvm, clif))
    llvm, clif = (read(path, os.path.basename(source)) for path in (llvm, clif))
    result = Comparison(mode not in ("stops", "steps"))
    least_same = 100
    asking = {
        "stops": (100, 100),
        "optimized-stops": (15, 300),
        "optimized-asked": (30, 40),
        "dependency-optimized": (20, 8),
        "dependency": (10, 15),
    }
    if mode in asking:
        count = stops(source, llvm, clif, result, mode != "optimized-stops", mode != "dependency")
        what = "variables asked for by name"
        least, least_same = asking[mode]
    elif mode == "steps":
        count, least, what = steps(llvm, clif, result), 200, "lines both step through"
    elif mode == "instructions":
        count, least, what = instructions(llvm, clif, result), 300, "instructions"
    else:
        sys.exit(__doc__)
    for error in dict.fromkeys(result.errors):
        print(f"::error::{error}")
    # A comparison of nothing is no success.
    if count < least or result.same < least_same:
        sys.exit(f"::error::only {count} {what}, {result.same} values compared")
    print(
        f"{mode}: {count} {what}; {result.same} values the same, {result.none} times none on the backend, "
        f"{result.alone} times only there, {result.coroutines} coroutines whose memory differs, "
        f"{result.unreadable} times not readable on LLVM, {len(result.errors)} errors"
    )
    sys.exit(bool(result.errors))


main()
