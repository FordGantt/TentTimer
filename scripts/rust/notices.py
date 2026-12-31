#!/usr/bin/env python3
"""Verify the Windows x64 NOTICE offline, or regenerate it with --write.

Use Python 3.11+ after fetching the locked crates for x86_64-pc-windows-gnu
and x86_64-pc-windows-msvc. No package code is built or executed here.

After a dependency change, review its licensing, supplements in the source
tree and bundled inputs before updating REVIEWED. Recheck linked runtime
objects and PE imports whenever the toolchain or target changes.

The audited toolchain section can be checked from any host. To rebuild it
from scratch, use Rust 1.101.0 x86_64-pc-windows-gnu with share/doc intact
and --sources DIR. Populate DIR with the upstream text files named in
SOURCES (save raw bytes as the key on the left). No downloads are automatic.
"""

import argparse
import hashlib
import html
import json
import re
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NOTICE = ROOT / "NOTICE"
REVIEWED = "c5460f1755afcdc35c17b1f037f37459619a193b085d3731561a4ebc0145bebb"
RUNTIME = "8570f8243ac69d2ae1a3e45ed4447fe60b3f983edb09c65ac0d67fecd5842052"
RUNTIME_TITLE = "Rust standard library and Windows runtime / Rust 标准库与 Windows 运行库"

PREFACE = """TentTimer
=========

Copyright (c) 2026 FordGantt (TentTimer modifications)
Copyright (c) 2026 Ugur Parmak (NapPilot)

TentTimer is an independent derivative of NapPilot by Ugur Parmak.
Original project: https://github.com/ugurpm/NapPilot
Source baseline: https://github.com/ugurpm/NapPilot/tree/5f21ed7d91e6f5be7c2ba12ae46b23aaf9de0c21
TentTimer source: https://github.com/FordGantt/TentTimer

TentTimer 的程序代码沿用 MIT 许可证。分发程序副本或其中的实质部分时，
请一并保留许可和版权声明。下文收录了仓库根目录 LICENSE 的全文。

The source code is distributed under the MIT license. Keep the original
copyright and permission notices with copies or substantial portions of
the software. The full text of the project's LICENSE follows."""

ARTWORK = """Application artwork / 应用图稿
----------------------------

应用图标的角色图稿由 FordGantt 使用 ChatGPT 对话模式生成，衍生
尺寸和界面截图也会展示该图稿。代码的 MIT 许可不授予第三方角色、
图案、名称或商标的权利。相关权利归各自权利人。使用这些素材不表示
权利人授权、认可或参与本项目。使用或再分发前请自行核实所需的许可。

FordGantt used ChatGPT in chat mode to generate the character artwork for
the application icon. Its variants and screenshots feature the same art.
The MIT license for the code does not grant rights to third-party
characters, designs, names or trademarks.
Those rights remain with their respective holders. No affiliation,
endorsement or permission from those holders is implied. Verify the rights
needed for your use or redistribution of these assets.

Third-party components / 第三方组件
-----------------------------------

第三方组件分别适用各自条款。使用或再分发前请阅读适用的许可和声明，
保留所需的版权及许可文本。如不接受适用条款，请勿使用或再分发相关组件。
Windows 提供系统字体和系统 DLL。发行包不附带字体文件和 Windows 系统 DLL。

Third-party components are subject to their own terms. Review the
applicable licenses and notices before use or redistribution and retain
the required texts. Do not use or redistribute components whose terms
you do not accept. Windows provides system fonts and system DLLs.
The packages include neither font files nor Windows system DLLs."""

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def clean(text):
    return "\n".join(line.rstrip() for line in text.splitlines()).strip("\n")


def command(*args):
    return subprocess.check_output(args, cwd=ROOT).decode("utf-8").strip()


def dependencies():
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text("utf-8"))
    checksums = {(p["name"], p["version"]): p["checksum"] for p in lock["package"]
                 if p.get("source") == REGISTRY}
    crates, roles = {}, {}
    for abi in ("gnu", "msvc"):
        info = json.loads(command("cargo", "metadata", "--locked", "--offline",
                                  "--format-version=1", "--all-features",
                                  "--filter-platform", "x86_64-pc-windows-" + abi))
        by_id = {p["id"]: p for p in info["packages"]}
        edges = {n["id"]: n["deps"] for n in info["resolve"]["nodes"]}
        macro = {i for i, p in by_id.items() if any("proc-macro" in t["kind"] for t in p["targets"])}
        for i, p in by_id.items():
            if i in info["workspace_members"]:
                continue
            require(p["source"] == REGISTRY, f"Review new dependency source {i}")
            key = (p["name"], p["version"])
            crates[key] = p, checksums[key]

        # Classify paths, keeping release ahead of build and development.
        # This is a conservative inventory, not a claim of symbol reachability.
        todo = [(i, 0) for i in info["workspace_members"]
                if by_id[i]["name"] in ("tt-app", "tt-setup")]
        require(len(todo) == 2, "Review release binary roots")
        seen = {}
        while todo:
            i, role = todo.pop()
            if role >= seen.get(i, 3):
                continue
            seen[i] = role
            key = (by_id[i]["name"], by_id[i]["version"])
            roles[key] = min(role, roles.get(key, 2))
            for dep in edges[i]:
                for kind in dep["dep_kinds"]:
                    stage = {None: 0, "build": 1, "dev": 2}[kind["kind"]]
                    todo.append((dep["pkg"], max(role, stage, int(dep["pkg"] in macro))))

    lines = sorted(f"{name} {v} {sha} {p['license']}"
                   for (name, v), (p, sha) in crates.items())
    fingerprint = digest("\n".join(lines).encode())
    require(fingerprint == REVIEWED,
            f"Review changed Windows packages and license files. Fingerprint {fingerprint}")
    return [(roles.get(key, 2), *crates[key]) for key in sorted(crates)]


def archive_notices(pkg, checksum):
    """Read only regular license members of the verified original .crate."""
    folder = Path(pkg["manifest_path"]).parent
    key = f"{pkg['name']}-{pkg['version']}"
    archive = folder.parents[2] / "cache" / folder.parent.name / f"{key}.crate"
    with archive.open("rb") as file:
        require(hashlib.file_digest(file, "sha256").hexdigest() == checksum,
                f"Cargo.lock checksum mismatch for {key}")
        file.seek(0)
        result = {}
        with tarfile.open(fileobj=file, mode="r|gz") as tar:
            for member in tar:
                name = member.name.removeprefix(key + "/")
                if not re.match(r"(?i)^(?:unlicen[cs]e|licen[cs]e|copyright|copying|"
                                r"notices?|patents|third[_-]?party|attribution)(?:$|[-._])",
                                name.rsplit("/", 1)[-1]):
                    continue
                require(member.isfile() and 0 < member.size <= 512_000,
                        f"Review unusual notice {member.name}")
                result[name] = clean(tar.extractfile(member).read().decode("utf-8-sig"))
    require(result, f"No license files found for {key}")
    return result


CREDITS = """Additional credits in package source files / 源文件内的其他署名

bitflags
  Copyright 2014 The Rust Project Developers.
chrono
  Copyright 2012-2014 The Rust Project Developers.
  Portions copyright (c) 2015, John Nagle.
flate2
  Copyright 2013 The Rust Project Developers.
form_urlencoded and percent-encoding
  Copyright 2013-2016 The rust-url developers.
icu_provider (src/marker.rs)
  Copyright 2015 The Rust Project Developers.
idna
  Copyright 2013 The rust-url developers.
  Copyright 2013-2014 The rust-url developers.
  Copyright 2016 The rust-url developers.
num-traits
  Copyright 2013-2014 The Rust Project Developers.
siphasher
  Copyright 2012-2015 The Rust Project Developers.
  Copyright 2014 The Rust Project Developers.
stable_deref_trait
  Copyright 2017 Robert Grosse
tempfile
  Copyright 2015 The Rust Project Developers.
url
  Copyright 2013-2015 The rust-url developers.
  Copyright 2013-2016 The rust-url developers.
  Copyright 2016 The rust-url developers.
uuid
  Copyright 2013-2014 The Rust Project Developers.
  Copyright 2018 The Uuid Project Developers."""


def licenses(packages, prefix):
    """Group identical terms without dropping distinct copyright lines."""
    groups = {}
    index = []
    for name, expression, files in packages:
        refs = []
        for filename, text in sorted(files.items()):
            signature = " ".join(text.split())
            require(signature, f"Empty notice in {name}")
            if signature not in groups:
                groups[signature] = (f"[{prefix}{len(groups) + 1:02}]", text, [])
            ref, _, labels = groups[signature]
            labels.append(f"  {name} / {filename}")
            if ref not in refs:
                refs.append(ref)
        require(refs, f"Missing notices for {name}")
        index.append(f"{name}   {expression}   {' '.join(refs)}")
    blocks = [f"{ref}\n" + "\n".join(labels) + "\n\n" + text
              for ref, text, labels in groups.values()]
    return "\n".join(index), "\n\n\n".join(blocks)


def cargo_section():
    records = dependencies()
    packages = []
    for role, p, checksum in records:
        label = f"{p['name']} {p['version']}"
        packages.append((label, p["license"], archive_notices(p, checksum)))
    index, terms = licenses(packages, "C")
    rows = index.splitlines()
    use = ["Application and installer dependencies / 应用与安装程序依赖",
           "Build tools and macros / 构建工具与宏",
           "Tests and development / 测试与开发"]
    groups = []
    for i, label in enumerate(use):
        group = [row for row, (role, _, _) in zip(rows, records, strict=True) if role == i]
        if group:
            groups.append(label + "\n\n" + "\n".join(group))
    intro = f"""Windows x64 Cargo inventory / Windows x64 依赖清单
-----------------------------------------------------

The following {len(records)} external packages are resolved by Cargo.lock for the
Windows x64 GNU and MSVC targets, including optional features, build
tools and tests. The groups describe dependency paths. Individual
executables can omit unused code. Each entry gives the package, version,
upstream license expression and references to its texts. Identical
texts are shared. In legacy Cargo expressions MIT/Apache-2.0 indicates
a choice of licenses. Third-party notices attached to a component also
apply to the portions they cover.

Package sources are available at https://crates.io/crates/NAME/VERSION
using the name and version below. Cargo.lock records archive checksums.

以下列出 Windows x64 的直接和间接依赖，包含可选功能、构建工具和测试依赖。
每项列明名称、版本、上游许可和对应文本编号。相同文本合并列出。"""
    return "\n\n".join([intro, *groups, CREDITS, "Cargo license texts / Cargo 许可全文", terms])


# Upstream text for compiler intrinsics, MinGW-w64 and the sources cited
# by image-webp. Rust Standard Library package notices come from share/doc.
RUST = "https://github.com/rust-lang/rust/blob/1.101.0/"
MINGW = "https://github.com/mingw-w64/mingw-w64/blob/v14.0.0/"
WEBP = "https://github.com/webmproject/libwebp/blob/e4f7a9f0c7c9fbfae1568bc7fa5c94b989b50872/"
SOURCES = {
    "rust-MIT": RUST + "LICENSE-MIT",
    "rust-compiler-builtins.txt": RUST + "library/compiler-builtins/LICENSE.txt",
    "rust-libm.txt": RUST + "library/compiler-builtins/libm/LICENSE.txt",
    "rust-library.lock": RUST + "library/Cargo.lock",
    "COPYING.MinGW-w64-runtime.txt": MINGW + "COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt",
    "COPYING": MINGW + "mingw-w64-libraries/winpthreads/COPYING",
    "webp-COPYING": WEBP + "COPYING",
    "webp-PATENTS": WEBP + "PATENTS",
}


def standard_library(docs, lock):
    # Match the x64 linker inputs against Rust's own library/Cargo.lock.
    # COPYRIGHT-library.html omits addr2line and the linked object version
    # in this release. COPYRIGHT.html contains both notices.
    text = (docs / "rust/COPYRIGHT.html").read_text("utf-8")
    packages = []
    runtime = {"addr2line", "adler2", "cfg-if", "gimli", "hashbrown", "libc",
               "memchr", "miniz_oxide", "object", "rustc-demangle"}
    for p in tomllib.loads(lock)["package"]:
        if p["name"] not in runtime:
            continue
        key = f"{p['name']}-{p['version']}"
        _, marker, rest = text.partition(f" {key}</h3>")
        require(marker, f"Missing Rust package notice for {key}")
        block = rest.partition("<h3>")[0]
        expression = re.search(r"<b>License:</b> (.*?)</p>", block)
        require(expression, f"Review Rust package license for {key}")
        matches = re.findall(r"<summary><code>(.*?)</code></summary>\s*<pre>(.*?)</pre>",
                             block, re.DOTALL)
        files = {name: clean(html.unescape(value)) for name, value in matches}
        packages.append((f"{p['name']} {p['version']}", html.unescape(expression[1]), files))
    require(len(packages) == len(runtime), "Review the standard library dependency set")
    return licenses(packages, "R")


def runtime_section(folder):
    if folder is None:
        _, marker, body = NOTICE.read_text("utf-8").partition(RUNTIME_TITLE)
        require(marker, "Rebuild the runtime notices with --sources")
        return marker + body.rstrip()

    docs = Path(command("rustc", "--print", "sysroot")) / "share/doc"
    source = {name: clean((folder / name).read_text("utf-8")) for name in SOURCES}
    parts = [RUNTIME_TITLE, """Reference builds use Rust 1.101.0. Rust and its standard library are
generally available under Apache-2.0 OR MIT. Copyrights remain with
the respective contributors. The compiler intrinsics include portions
under MIT and Apache-2.0 with the LLVM exception. The following notices
include the standard library, compiler-builtins, bundled math routines
and the Unicode tables, with the relevant third-party texts below.

Rust 1.101.0
https://github.com/rust-lang/rust/tree/1.101.0/library
https://thanks.rust-lang.org

Copyright The Rust Project Developers
Copyright 2003-2019 University of Illinois at Urbana-Champaign
Copyright 2014 Alex Crichton (backtrace)
Copyright 2019 The Crossbeam Project Developers (std::sync::mpmc)
Copyright 1991-2024 Unicode, Inc. (Unicode tables)"""]

    def include(key):
        parts.extend([SOURCES[key], source[key]])

    include("rust-MIT")
    for name in ["rust-compiler-builtins.txt", "rust-libm.txt"]:
        include(name)
    parts.append(clean((docs / "rust/licenses/Unicode-3.0.txt").read_text("utf-8")))
    index, texts = standard_library(docs, source["rust-library.lock"])
    parts.extend(["Standard library dependencies / 标准库依赖",
                  SOURCES["rust-library.lock"], index, texts])

    parts.append("""Other source credits / 其他来源

The alpha blending and YUV conversion routines in image-webp refer to
work from libwebp. The following notices accompany those credits. The
packages use the Rust implementation and contain no libwebp DLL.""")
    include("webp-COPYING")
    include("webp-PATENTS")

    parts.append("""GNU toolchain runtime / GNU 工具链运行库

The Windows x64 GNU builds use MinGW-w64 14.0.0 and GCC 16.2.0.
The following are upstream notices for the MinGW-w64 runtime and
winpthreads. They cover the upstream distribution, which also includes
files for other uses. Windows headers and IDL files are not bundled.
These runtime notices concern GNU builds.""")
    include("COPYING.MinGW-w64-runtime.txt")
    include("COPYING")
    parts.append("""GCC runtime library / GCC 运行库

The GCC runtime portions are distributed under the GNU General Public
License, version 3 or later, with the GCC Runtime Library Exception 3.1.
The exception and underlying license are reproduced below for the runtime.
The project code remains under the MIT license stated above.

https://gcc.gnu.org/releases.html
https://github.com/gcc-mirror/gcc/blob/releases/gcc-16.2.0/COPYING.RUNTIME
https://github.com/gcc-mirror/gcc/blob/releases/gcc-16.2.0/COPYING3""")
    for name in ["COPYING.RUNTIME", "COPYING3"]:
        parts.append(clean((docs / name).read_text("utf-8")))
    return "\n\n".join(parts)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="compare with NOTICE (default)")
    mode.add_argument("--write", action="store_true", help="regenerate NOTICE")
    parser.add_argument("--sources", type=Path,
                        help="regenerate the pinned runtime section using upstream files")
    args = parser.parse_args()
    runtime = runtime_section(args.sources)
    checksum = digest(runtime.encode())
    require(checksum == RUNTIME, f"Review changed runtime texts. Fingerprint {checksum}")
    copyright_text = (ROOT / "LICENSE").read_text("utf-8").strip()
    blocks = [PREFACE, copyright_text, ARTWORK, cargo_section(), runtime]
    expected = ("\n\n".join(blocks) + "\n").encode()
    if args.write:
        NOTICE.write_bytes(expected)
    else:
        require(NOTICE.read_bytes() == expected, "NOTICE differs. Review and run with --write")
    print(f"NOTICE verified, {len(expected)} bytes, SHA-256 {digest(expected)}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError, tarfile.TarError) as exc:
        sys.exit(f"NOTICE: {exc}")
