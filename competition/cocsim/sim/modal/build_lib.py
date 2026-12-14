"""Builds libcocsim.so for Linux x86_64 against an old glibc and checks it where it will run.

    MODAL_PROFILE=rltesting uvx --python 3.12 --from modal==1.7.0 modal run modal/build_lib.py \
        --cases CASES.json --out DIST [--expect MAC_RESULTS.json] [--volume-dir /vol/cocsim]

1. build: manylinux2014 (CentOS 7, glibc 2.17) with rustup's Rust 1.88 runs `cargo build --release --lib --bin cocsim`
   on this checkout (target and .git left out; the commit goes in COCSIM_COMMIT, which cocsim_version reports, and
   engine_sha256 in COCSIM_ENGINE_SHA256: the values build.json records, read once when this file is imported). It
   records the library's SHA-256, the GLIBC symbol versions it needs (objdump -T) and its NEEDED libraries, then plays
   the cases with the library and with the command built beside it (python/abi_check.py --cli): every reply must
   equal the command's.
2. check: Halo 1.3.1's Hopper image (public.ecr.aws/whitecircle/halo:hopper-1.3.1, x86_64, no Rust, nothing
   installed) loads the library with ctypes from the image's own Python and plays the cases again: every reply must
   equal the build container's. With --volume-dir (a folder under /vol, the raidbench-inkling-cache volume) the
   library, include/cocsim.h and build.json are then copied there; nothing else on the volume is touched.
3. Writes libcocsim.so, the Linux cocsim command, cocsim.h, build.json (with the commit and engine_sha256, which ties
   the library to the crate's source in whichever repository holds it) and both containers' results to --out. With
   --expect (abi_check results from another machine, such as the Mac) build.json also counts where they differ.

CASES.json is abi_check's case file. The table export holds the client's data tables, which are not redistributed: it
is mounted into the containers at run time, never baked into an image or put in a public repository.
"""

import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

import modal

REPO = Path(__file__).resolve().parents[1]
# Beside the crate (competition/cocsim/sim in the team repo).
DATA = Path(os.environ.get("COCSIM_DATA", REPO.parent / "data/coc-18.600.7-th18.json"))
HALO_IMAGE = "public.ecr.aws/whitecircle/halo:hopper-1.3.1"
RUST = "1.88.0"
CPU = 8
# What the library is built from (engine_sha256): the crate's source, and the files at the crate's root that cargo
# reads without being named (build.rs, .cargo/config.toml, rust-toolchain and rust-toolchain.toml).
ENGINE = ("src", "include", "Cargo.toml", "Cargo.lock", "build.rs", ".cargo", "rust-toolchain", "rust-toolchain.toml")


def git(*args: str) -> str:
    """Output of a git command run in the crate's folder; empty when it fails (outside a repository) or there is no
    git."""
    try:
        return subprocess.run(["git", "-C", str(REPO), *args], capture_output=True, text=True).stdout
    except (OSError, UnicodeDecodeError):
        return ""


def engine_sha256() -> str:
    """SHA-256 of the crate's engine as checked out, the same in any repository that holds the crate: of the sorted
    `sha256sum` lines ("HASH  PATH", PATH relative to the crate) of the tracked files under src/ and include/, of
    Cargo.toml and Cargo.lock, and of build.rs, .cargo/ and rust-toolchain(.toml) when the repository tracks them.
    In a shell in the crate:
        git ls-files -z src include Cargo.toml Cargo.lock build.rs .cargo rust-toolchain rust-toolchain.toml |
            LC_ALL=C sort -z | xargs -0 shasum -a 256 | shasum -a 256
    "unknown" (and the commit dirty) when there is no git or repository, or one of those files cannot be read, such
    as a tracked file deleted from the working tree.
    """
    paths = sorted(p for p in git("ls-files", "-z", "--", *ENGINE).split("\0") if p)
    try:
        lines = "".join(f"{hashlib.sha256((REPO / p).read_bytes()).hexdigest()}  {p}\n" for p in paths)
    except OSError:
        return "unknown"
    return hashlib.sha256(lines.encode()).hexdigest() if paths else "unknown"


def provenance() -> tuple[str, str]:
    """The commit and engine_sha256() of the checkout. The commit is HEAD of the repository holding the crate, marked
    dirty when tracked files under the crate differ from it, files under ENGINE are untracked, or engine_sha256() is
    unknown. In a container: the build image's COCSIM_COMMIT and COCSIM_ENGINE_SHA256."""
    if not modal.is_local():
        return os.environ.get("COCSIM_COMMIT", "unknown"), os.environ.get("COCSIM_ENGINE_SHA256", "unknown")
    engine = engine_sha256()
    head = git("rev-parse", "HEAD").strip()
    dirty = (
        git("status", "--porcelain", "--untracked-files=no", "--", ".").strip()
        or git("status", "--porcelain", "--untracked-files=all", "--", *ENGINE).strip()
        or engine == "unknown"
    )
    return (head or "unknown") + ("-dirty" if dirty else ""), engine


# Taken once, when the module is imported: `modal run` builds the images before main runs, so the build image's
# environment (COCSIM_COMMIT is what cocsim_version reports) and build.json both take the commit and engine_sha256
# from here.
COMMIT, ENGINE_SHA256 = provenance()

build_image = (
    modal.Image.from_registry("quay.io/pypa/manylinux2014_x86_64", add_python="3.12")
    .entrypoint([])
    .run_commands(f"curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain {RUST}")
    .env({"COCSIM_COMMIT": COMMIT, "COCSIM_ENGINE_SHA256": ENGINE_SHA256})
    .add_local_dir(
        REPO,
        "/cocsim",
        copy=True,
        ignore=["target", "**/target", ".git", "**/__pycache__", "modal", "python", "evalsets"],
    )
    .run_commands(
        "cd /cocsim && . /root/.cargo/env && cargo build --release --locked --lib --bin cocsim"
        " && strip --strip-debug target/release/libcocsim.so"
    )
    .add_local_file(REPO / "python/abi_check.py", "/check/abi_check.py")
    .add_local_file(DATA, "/data/th18.json")
)
halo_image = (
    modal.Image.from_registry(HALO_IMAGE)
    .entrypoint([])
    .add_local_file(REPO / "python/abi_check.py", "/check/abi_check.py")
    .add_local_file(DATA, "/data/th18.json")
)

app = modal.App("cocsim-build-lib")
volume = modal.Volume.from_name("raidbench-inkling-cache")


def sh(command: str) -> str:
    done = subprocess.run(command, shell=True, capture_output=True, text=True)
    return (done.stdout + done.stderr).strip()


def abi_check(lib: str, cases: str, extra: list[str]) -> dict:
    """Runs python/abi_check.py with this container's Python; its results file and exit status."""
    Path("/tmp/cases.json").write_text(cases)
    done = subprocess.run(
        [
            sys.executable,
            "/check/abi_check.py",
            "--lib",
            lib,
            "--data",
            "/data/th18.json",
            "--cases",
            "/tmp/cases.json",
            "--out",
            "/tmp/results.json",
            "--jobs",
            str(CPU),
            *extra,
        ],
        capture_output=True,
        text=True,
    )
    results = json.loads(Path("/tmp/results.json").read_text()) if Path("/tmp/results.json").exists() else {}
    return {"exit": done.returncode, "stdout": done.stdout[-4000:], "stderr": done.stderr[-4000:], "results": results}


@app.function(image=build_image, cpu=CPU, memory=8192, timeout=3600)
def build(cases: str) -> dict:
    so, cli = "/cocsim/target/release/libcocsim.so", "/cocsim/target/release/cocsim"
    glibc = sorted(
        set(sh(f"objdump -T {so} | grep -o 'GLIBC_[0-9.]*'").split()), key=lambda v: [int(x) for x in v[6:].split(".")]
    )
    info = {
        "sha256": hashlib.sha256(Path(so).read_bytes()).hexdigest(),
        "bytes": Path(so).stat().st_size,
        "glibc_versions_needed": glibc,
        "glibc_symbols": sh(f"objdump -T {so} | grep GLIBC_ | awk '{{print $(NF-1), $NF}}' | sort -u").splitlines(),
        "needed": sh(f"readelf -d {so} | grep NEEDED").splitlines(),
        "exports": sh(f"nm -D --defined-only {so} | grep ' T cocsim_' | awk '{{print $3}}'").split(),
        "build_glibc": sh("ldd --version | head -1"),
        "build_os": sh("cat /etc/redhat-release"),
        "rustc": sh("/root/.cargo/bin/rustc --version"),
        "cli_sha256": hashlib.sha256(Path(cli).read_bytes()).hexdigest(),
    }
    checked = abi_check(so, cases, ["--cli", cli])
    return {"info": info, "check": checked, "so": Path(so).read_bytes(), "cli": Path(cli).read_bytes()}


@app.function(image=halo_image, cpu=CPU, memory=8192, timeout=3600, volumes={"/vol": volume})
def check(so: bytes, cases: str, expect: dict, files: dict, volume_dir: str) -> dict:
    lib = "/tmp/libcocsim.so"
    Path(lib).write_bytes(so)
    Path("/tmp/expect.json").write_text(json.dumps(expect))
    checked = abi_check(lib, cases, ["--expect", "/tmp/expect.json"])
    host = {
        "glibc": sh("ldd --version | head -1"),
        "os": sh("grep PRETTY_NAME /etc/os-release"),
        "python": sys.version,
        "ldd": sh(f"ldd {lib}"),
        "image": HALO_IMAGE,
    }
    wrote = []
    if volume_dir and checked["exit"] == 0:
        if not volume_dir.startswith("/vol/"):
            raise ValueError(f"--volume-dir {volume_dir} is not under /vol")
        folder = Path(volume_dir)
        folder.mkdir(parents=True, exist_ok=True)
        for name, data in files.items():
            (folder / name).write_bytes(data)
            wrote.append(str(folder / name))
        volume.commit()
    return {"host": host, "check": checked, "wrote": wrote}


@app.local_entrypoint()
def main(cases: str, out: str, expect: str = "", volume_dir: str = ""):
    case_text = Path(cases).read_text()
    dist = Path(out)
    dist.mkdir(parents=True, exist_ok=True)
    built = build.remote(case_text)
    (dist / "libcocsim.so").write_bytes(built["so"])
    (dist / "cocsim").write_bytes(built["cli"])
    (dist / "cocsim").chmod(0o755)
    header = (REPO / "include/cocsim.h").read_bytes()
    (dist / "cocsim.h").write_bytes(header)
    (dist / "results-linux-build.json").write_text(json.dumps(built["check"]["results"], indent=1))
    info = {
        "commit": COMMIT,
        "engine_sha256": ENGINE_SHA256,
        **built["info"],
        "build_check": built["check"]["results"].get("summary"),
        "build_check_exit": built["check"]["exit"],
    }
    if expect:
        other = json.loads(Path(expect).read_text())["rows"]
        mine = built["check"]["results"]["rows"]
        differ = [k for k in mine if k in other and mine[k]["lib"] != other[k]["lib"]]
        info["vs_expect"] = {
            "file": expect,
            "compared": sum(k in other for k in mine),
            "differ": len(differ),
            "first": differ[:10],
        }
    sys.stdout.write(json.dumps({k: v for k, v in info.items() if k != "glibc_symbols"}, indent=1) + "\n")
    if built["check"]["exit"] != 0:
        sys.stdout.write(f"{built['check']['stdout']} {built['check']['stderr']}\n")
        raise SystemExit(
            "the library and the command disagree in the build container; nothing checked in the Halo image"
        )
    files = {
        "libcocsim.so": built["so"],
        "cocsim.h": header,
        "libcocsim.build.json": json.dumps(info, indent=1).encode(),
    }
    checked = check.remote(built["so"], case_text, built["check"]["results"], files, volume_dir)
    (dist / "results-halo.json").write_text(json.dumps(checked["check"]["results"], indent=1))
    info["halo"] = {
        **checked["host"],
        "summary": checked["check"]["results"].get("summary"),
        "exit": checked["check"]["exit"],
        "wrote": checked["wrote"],
    }
    (dist / "build.json").write_text(json.dumps(info, indent=1))
    sys.stdout.write(json.dumps(info["halo"], indent=1) + "\n")
    if checked["check"]["exit"] != 0:
        sys.stdout.write(f"{checked['check']['stdout']} {checked['check']['stderr']}\n")
        raise SystemExit("the library's replies in the Halo image differ from the build container's")
