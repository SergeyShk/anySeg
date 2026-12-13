import importlib
import importlib.metadata
import inspect
import re
import shutil
import subprocess
import sys
import sysconfig
import tomllib
import zipfile
from pathlib import Path

import pytest

import anyseg

ROOT = Path(__file__).parents[1]


def test_version():
    assert re.fullmatch(r"\d+\.\d+\.\d+(\.dev\d+)?", anyseg.__version__)
    assert anyseg.__version__ == importlib.metadata.version("anyseg")


def test_crate_version():
    with (ROOT / "Cargo.toml").open("rb") as file:
        crate = tomllib.load(file)["workspace"]["package"]["version"]
    with (ROOT / "pyproject.toml").open("rb") as file:
        package = tomllib.load(file)["project"]["version"]
    assert crate == re.sub(r"\.dev(\d+)$", r"-dev.\1", package)


def test_public_names():
    assert anyseg.__all__ == sorted(anyseg.__all__)
    assert all(hasattr(anyseg, name) for name in anyseg.__all__)
    assert anyseg.Segmenter.__module__ == anyseg.Span.__module__ == "anyseg"


PROTOCOL = ("__contains__", "__eq__", "__getitem__", "__hash__", "__iter__", "__len__", "__next__")


def _signature(obj):
    if inspect.isclass(obj) and "__new__" not in vars(obj):
        return ""
    try:
        signature = inspect.signature(obj)
    except (TypeError, ValueError):
        return ""
    parameters = [p.replace(annotation=p.empty) for p in signature.parameters.values()]
    return str(signature.replace(parameters=parameters, return_annotation=signature.empty))


def _columns():
    """The columns a document reads and those it sets, by the attributes of a word"""
    document = anyseg.Document.from_tokens("a", [0], [1])
    lines = []
    for name in dir(anyseg.Word):
        try:
            value = document.column(name)
        except ValueError:
            continue
        lines.append(f"Document.column: {name}")
        try:
            document.set_columns(**{name: value})
        except ValueError:
            continue
        lines.append(f"Document.set_columns: {name}")
    return lines


def _api():
    lines = _columns()
    for name in anyseg.__all__:
        obj = getattr(anyseg, name)
        lines.append(name + _signature(obj))
        if inspect.isclass(obj):
            members = [m for m in dir(obj) if not m.startswith("_")]
            # Inherited too: a class with __eq__ but no __hash__ of its own is not hashable
            members += [m for m in PROTOCOL if getattr(obj, m, None) is not None]
            lines += [f"{name}.{m}{_signature(getattr(obj, m))}" for m in members]
    return set(lines)


def test_api():
    # A line is changed only to add a parameter with a default (docs/installation.md#compatibility)
    stored = set((ROOT / "tests" / "api.txt").read_text(encoding="utf-8").splitlines())
    current = _api()
    assert not stored - current, f"removed or changed: {sorted(stored - current)}"
    assert not current - stored, f"add to tests/api.txt: {sorted(current - stored)}"


def test_extension():
    extension = importlib.import_module("anyseg._anyseg")
    assert Path(extension.__file__).parent == Path(anyseg.__file__).parent


@pytest.mark.skipif(shutil.which("cargo") is None, reason="the crates are read with cargo")
def test_third_party_notices(tmp_path):
    # The notices follow Cargo.lock: after a change of it, run python scripts/notices.py
    path = tmp_path / "notices.txt"
    subprocess.run(
        [sys.executable, str(ROOT / "scripts" / "notices.py"), str(path)],
        capture_output=True,
        check=True,
    )
    expected = (ROOT / "THIRD-PARTY-NOTICES.txt").read_text(encoding="utf-8")
    assert path.read_text(encoding="utf-8") == expected, "run python scripts/notices.py"


def test_package_data():
    assert (Path(anyseg.__file__).parent / "py.typed").is_file()


@pytest.mark.skipif(shutil.which("uv") is None, reason="the wheel is built with uv")
def test_wheel_contents(tmp_path):
    subprocess.run(
        [
            "uv",
            "build",
            "--wheel",
            "--python",
            sys.executable,
            "--out-dir",
            str(tmp_path),
            str(ROOT),
        ],
        capture_output=True,
        check=True,
    )
    (wheel,) = tmp_path.glob("*.whl")
    assert ("-abi3-" in wheel.name) != bool(sysconfig.get_config_var("Py_GIL_DISABLED"))
    with zipfile.ZipFile(wheel) as archive:
        names = set(archive.namelist())
    assert {
        "anyseg/__init__.py",
        "anyseg/_anyseg.pyi",
        "anyseg/py.typed",
    } <= names
    licenses = {name.rsplit("/", 1)[-1] for name in names if "/licenses/" in name}
    assert licenses == {"LICENSE.txt", "THIRD-PARTY-NOTICES.txt"}
    modules = [
        name for name in names if re.fullmatch(r"anyseg/_anyseg(\.[\w-]+)?\.(so|pyd)", name)
    ]
    assert len(modules) == 1
    assert all(name.startswith(("anyseg/", "anyseg-")) for name in names)
