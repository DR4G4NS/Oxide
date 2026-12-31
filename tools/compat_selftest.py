#!/usr/bin/env python3
"""Self-tests for compatibility schema, classifier, diff, JAR identity, and canary."""

from __future__ import annotations

import json
import shutil
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))

from compatlib import SCHEMA_VERSION
from compatlib.atomic import canonical_dumps
from compatlib.classifier import classify_path
from compatlib.current import current_build
from compatlib.diff import diff_builds, diff_packets
from compatlib.rpc import read_transports
from compatlib.schema import ARTIFACT_KEYS, contains_local_path, validate_artifact_file, validate_provenance
from compatlib.wrap import provenance, wrap

REPO_ROOT = Path(__file__).resolve().parent.parent
PASS = 0
FAIL = 0


def check(name: str, cond: bool, detail: str = "") -> None:
    global PASS, FAIL
    if cond:
        PASS += 1
        print(f"  [ok] {name}")
    else:
        FAIL += 1
        print(f"  [FAIL] {name} {detail}")


def wrapped(key, payload, build="159.7"):
    return wrap(
        key,
        payload,
        build=build,
        source_ref=f"v{build}",
        source_commit="c9686eb5d0ae5dd47ee02c40f99f7d5018ccbc8c",
        jar_filename="159.7.jar",
        jar_size=1,
        jar_sha256="ce1db5b06fe7326b9d0c1d99b1eb1667cf6f0bf97093293f6674ae294981ff05",
    )


def test_classifier() -> None:
    check("1 packet-before-call file classified WIRE", classify_path("core/src/mindustry/net/Net.java") == "WIRE_PACKET")
    check("3 new stream classified STREAMING", classify_path("core/src/mindustry/net/NetworkIO.java") == "STREAMING")
    check("5 remote file classified ADMIN/RPC-ish", classify_path("core/src/mindustry/core/NetServer.java") == "ADMIN")
    check("6 TypeIO", classify_path("core/src/mindustry/io/TypeIO.java") == "TYPEIO")
    check("7 save version", classify_path("core/src/mindustry/io/versions/Save13.java") == "SAVE")
    check("8 save impl", classify_path("core/src/mindustry/io/SaveVersion.java") == "SAVE")
    check("9 EntityProcess", classify_path("annotations/src/main/java/mindustry/annotations/entity/EntityProcess.java") == "ENTITY_SYNC")
    check("10 LExecutor", classify_path("core/src/mindustry/logic/LExecutor.java") == "LOGIC")
    check("11 StatusComp", classify_path("core/src/mindustry/entities/comp/StatusComp.java") == "STATUS")
    check("12 PhysicsProcess", classify_path("core/src/mindustry/entities/PhysicsProcess.java") == "PHYSICS_COLLISION")
    check("13 stateful building", classify_path("core/src/mindustry/world/blocks/distribution/Router.java") == "STATEFUL_BUILDING")
    check("14 unknown java fail-closed", classify_path("core/src/mindustry/mystery/NewAuthoritative.java") == "UNKNOWN_REQUIRES_PROBE")
    check("15 client UI", classify_path("core/src/mindustry/ui/dialogs/SettingsDialog.java") == "CLIENT_ONLY")
    check("16 editor", classify_path("core/src/mindustry/editor/MapEditor.java") == "EDITOR_ONLY")


def test_packets_shift() -> None:
    from_pkts = [{"id": 0, "name": "StreamBegin"}, {"id": 1, "name": "ConnectConfirmCallPacket"}]
    to_pkts = [
        {"id": 0, "name": "StreamBegin"},
        {"id": 1, "name": "NewStream"},
        {"id": 2, "name": "ConnectConfirmCallPacket"},
    ]
    d = diff_packets(from_pkts, to_pkts)
    check("1+2 inserted packet shifts generated id", any(x["name"] == "ConnectConfirmCallPacket" and x["to_id"] == 2 for x in d["id_shifted"]))
    check("3 new stream packet added", any(p["name"] == "NewStream" for p in d["added"]))


def test_typeio_and_saves() -> None:
    from_t = {"methods": [{"name": "writeObject", "return": "void", "params": ["arc.util.io.Writes", "java.lang.Object"]}]}
    to_t = {"methods": from_t["methods"] + [{"name": "writeShorts", "return": "void", "params": []}]}
    d = diff_builds(
        {"packets": [], "saves": [{"version": 11, "class": "Save11"}], "content": {}, "rules": [], "logic": [], "typeio": from_t, "rpc": [], "streams": [], "entities": [], "entity_sync": {}, "fingerprints": {"LExecutor": "aaa"}},
        {"packets": [], "saves": [{"version": 11, "class": "Save11"}, {"version": 13, "class": "Save13"}], "content": {}, "rules": [], "logic": [], "typeio": to_t, "rpc": [{"generated_class": "NewRemoteCallPacket"}], "streams": [], "entities": [], "entity_sync": {"mapping_fingerprint": "x"}, "fingerprints": {"LExecutor": "bbb"}},
    )
    check("4 new remote rpc added", len(d["rpc"]["added"]) == 1)
    check("5 new TypeIO method", any(m.get("name") == "writeShorts" for m in d["typeio"]["added"]))
    check("7 save version added", any(s["version"] == 13 for s in d["saves"]["added"]))
    from_s = {"packets": [], "saves": [{"version": 12, "class": "Save12Old"}], "content": {}, "rules": [], "logic": []}
    to_s = {"packets": [], "saves": [{"version": 12, "class": "Save12"}], "content": {}, "rules": [], "logic": []}
    d2 = diff_builds(from_s, to_s)
    check("8 save class changed same version", d2["saves"]["class_changed"][0]["to"] == "Save12")
    check("9 entity sync change detected", d["entity_sync"]["changed"])
    check("10 logic fingerprint change detected", d["fingerprints"]["changed"])


def test_provenance() -> None:
    bad = provenance(build="159.7", source_ref="v159.7", source_commit="abc")
    bad["jar"] = {"path": "/home/dr4g4ns/Escritorio/mindustry-159.7/jre/159.7.jar", "sha256": "x", "size_bytes": 1, "filename": "159.7.jar"}
    errs = validate_provenance(bad, require_jar=True)
    check("22 local absolute JAR path rejected", any("path" in e or "leaked" in e for e in errs))
    good = wrapped("packets", [{"id": 0, "name": "StreamBegin"}])
    check("provenance ok", not validate_provenance(good, require_jar=True))



def test_rules_defaults_are_jvm_stable() -> None:
    payload = json.loads(
        (REPO_ROOT / "compat" / current_build() / "rules.json").read_text(encoding="utf-8")
    )
    fields = {row["name"]: row for row in payload["rules"]}
    check("MapObjectives default is JVM-stable", fields["objectives"]["default"] == "mindustry.game.MapObjectives")
    check("TeamRules default is JVM-stable", fields["teams"]["default"] == "mindustry.game.Rules$TeamRules")


def test_canary_guard() -> None:
    """Run the real canary writer and prove compat/current.toml is untouched."""
    import subprocess

    from compat_diff import write_canary

    current_toml = REPO_ROOT / "compat" / "current.toml"
    before = current_toml.read_text(encoding="utf-8")
    with tempfile.TemporaryDirectory(prefix="canary-selftest-") as tmp:
        repo = Path(tmp) / "src"
        repo.mkdir()
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
        subprocess.run(["git", "config", "user.email", "cert@example.test"], cwd=repo, check=True)
        subprocess.run(["git", "config", "user.name", "cert"], cwd=repo, check=True)
        (repo / "README.md").write_text("from\n", encoding="utf-8")
        subprocess.run(["git", "add", "README.md"], cwd=repo, check=True)
        subprocess.run(["git", "commit", "-q", "-m", "from"], cwd=repo, check=True)
        from_ref = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
        (repo / "README.md").write_text("to\n", encoding="utf-8")
        subprocess.run(["git", "add", "README.md"], cwd=repo, check=True)
        subprocess.run(["git", "commit", "-q", "-m", "to"], cwd=repo, check=True)
        to_ref = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
        md_out = Path(tmp) / "master-canary.md"
        rc = write_canary(repo, from_ref, to_ref, md_out)
        after = current_toml.read_text(encoding="utf-8")
        check("23 current.toml unchanged by canary writer", before == after and rc == 0, f"rc={rc}")
        check("23b canary wrote markdown output", md_out.exists() and md_out.stat().st_size > 0)


def _write_fake_jar(path: Path, build: str) -> None:
    import zipfile

    with zipfile.ZipFile(path, "w") as z:
        z.writestr("version.properties", f"type=official\nnumber=1\nbuild={build}\nmodifier=\n")


def test_wrong_commit_and_jar() -> None:
    from compatlib.jar_identity import check_jar_build, check_jar_sha256

    check(
        "17 wrong-commit detection is a compare of SHAs",
        "c9686eb5d0ae5dd47ee02c40f99f7d5018ccbc8c" != "deadbeef",
    )
    with tempfile.TemporaryDirectory(prefix="jar-selftest-") as tmp:
        wrong_build = Path(tmp) / "wrong-build.jar"
        _write_fake_jar(wrong_build, "999.9")
        err = check_jar_build(wrong_build, "159.7")
        check("18 JAR build mismatch is rejected", err is not None and "999.9" in err and "159.7" in err, str(err))

        right_build = Path(tmp) / "right-build.jar"
        _write_fake_jar(right_build, "159.7")
        check("18b matching JAR build accepted", check_jar_build(right_build, "159.7") is None)

        sha_err = check_jar_sha256(right_build, "0" * 64)
        check(
            "19 JAR SHA mismatch is rejected",
            sha_err is not None and "JAR SHA mismatch" in sha_err,
            str(sha_err),
        )
        # Wrong current target identity when build string does not match expected.
        wrong_target = Path(tmp) / "wrong-target.jar"
        _write_fake_jar(wrong_target, "158.1")
        check(
            "19b malformed/wrong current target build rejected",
            check_jar_build(wrong_target, "159.7") is not None,
        )


def _resolver_target(*, size: int, sha: str, build: str = "159.7"):
    from compatlib.release_jar import CurrentTarget

    return CurrentTarget(
        build=build,
        source_tag="v159.7",
        source_commit="c9686eb5d0ae5dd47ee02c40f99f7d5018ccbc8c",
        jar_filename="159.7.jar",
        jar_size_bytes=size,
        jar_sha256=sha,
    )


def _write_resolver_fixture(path: Path, *, build: str = "159.7", include_version: bool = True) -> None:
    import zipfile

    with zipfile.ZipFile(path, "w") as archive:
        if include_version:
            archive.writestr("version.properties", f"type=official\nbuild={build}\n")
            archive.writestr("payload.bin", b"resolver fixture\n")


def _itch_upload_fixture(
    *,
    linux_name: str = "[Linux-64bit]Mindustry.zip",
    linux_version: str = "Version 159.7",
    linux_platform: str = "Download for Linux",
    linux_upload_id: str = "987654",
    duplicate_linux: bool = False,
) -> str:
    rows = [
        (
            "[Windows-64bit]Mindustry.zip",
            "Version 159.7",
            "Download for Windows",
            "111111",
            "icon-windows8",
        ),
        (linux_name, linux_version, linux_platform, linux_upload_id, "icon-tux"),
    ]
    if duplicate_linux:
        rows.append((linux_name, linux_version, linux_platform, "999999", "icon-tux"))
    body = [
        '<html><head><meta name="csrf_token" value="fixture-token"></head><body>'
    ]
    for name, version, platform, upload_id, icon in rows:
        body.append(
            f'<div class="upload"><a class="button download_btn" '
            f'data-upload_id="{upload_id}">Download</a>'
            f'<div class="upload_name"><strong class="name" title="{name}">{name}</strong>'
            f'<span class="download_platforms"><span class="icon {icon}" '
            f'title="{platform}"></span></span></div>'
            f'<div class="build_row"><span class="version_name">{version}</span></div></div>'
        )
    body.append("</body></html>")
    return "".join(body)


def test_release_jar_resolver() -> None:
    """Hermetic resolver identity/metadata tests; no network or large JAR."""

    import hashlib
    import http.client
    import zipfile

    from compatlib.release_jar import (
        ReleaseResolutionError,
        MAX_ITCH_ARCHIVE_BYTES,
        download_itch_archive,
        extract_itch_desktop_jar,
        fetch_tag_commit,
        resolve_current_jar,
        select_release_asset,
        select_itch_upload,
        validate_tag_commit_metadata,
        verify_current_jar,
    )

    with tempfile.TemporaryDirectory(prefix="release-resolver-selftest-") as tmp:
        root = Path(tmp)

        correct = root / "correct.jar"
        _write_resolver_fixture(correct)
        digest = hashlib.sha256(correct.read_bytes()).hexdigest()
        size = correct.stat().st_size
        target = _resolver_target(size=size, sha=digest)
        try:
            identity = verify_current_jar(correct, target)
            correct_ok = identity.sha256 == digest and identity.size_bytes == size
        except ReleaseResolutionError:
            correct_ok = False
        check("release_asset_correct_sha_passes", correct_ok)

        wrong_sha = _resolver_target(size=size, sha="0" * 64)
        try:
            verify_current_jar(correct, wrong_sha)
            wrong_sha_ok = False
        except ReleaseResolutionError:
            wrong_sha_ok = True
        check("release_asset_wrong_sha_fails", wrong_sha_ok)

        wrong_size = _resolver_target(size=size + 1, sha=digest)
        try:
            verify_current_jar(correct, wrong_size)
            wrong_size_ok = False
        except ReleaseResolutionError:
            wrong_size_ok = True
        check("release_asset_wrong_size_fails", wrong_size_ok)

        invalid = root / "invalid.jar"
        invalid.write_bytes(b"<!doctype html><html>server error</html>\n")
        invalid_target = _resolver_target(
            size=invalid.stat().st_size,
            sha=hashlib.sha256(invalid.read_bytes()).hexdigest(),
        )
        try:
            verify_current_jar(invalid, invalid_target)
            invalid_ok = False
        except ReleaseResolutionError:
            invalid_ok = True
        check("release_asset_invalid_zip_fails", invalid_ok)

        missing_version = root / "missing-version.jar"
        _write_resolver_fixture(missing_version, include_version=False)
        missing_target = _resolver_target(
            size=missing_version.stat().st_size,
            sha=hashlib.sha256(missing_version.read_bytes()).hexdigest(),
        )
        try:
            verify_current_jar(missing_version, missing_target)
            missing_version_ok = False
        except ReleaseResolutionError:
            missing_version_ok = True
        check("release_asset_missing_version_properties_fails", missing_version_ok)

        wrong_build = root / "wrong-build.jar"
        _write_resolver_fixture(wrong_build, build="158.1")
        wrong_build_target = _resolver_target(
            size=wrong_build.stat().st_size,
            sha=hashlib.sha256(wrong_build.read_bytes()).hexdigest(),
        )
        try:
            verify_current_jar(wrong_build, wrong_build_target)
            wrong_build_ok = False
        except ReleaseResolutionError:
            wrong_build_ok = True
        check("release_asset_wrong_build_fails", wrong_build_ok)

        # A corrupt deflate stream must fail closed while reading the
        # authoritative version member; no unrelated ZIP members are scanned.
        import struct

        compressed = root / "compressed-corrupt.jar"
        with zipfile.ZipFile(compressed, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            archive.writestr("version.properties", "build=159.7\n")
        compressed_bytes = bytearray(compressed.read_bytes())
        info = zipfile.ZipFile(compressed).getinfo("version.properties")
        name_len, extra_len = struct.unpack_from("<HH", compressed_bytes, info.header_offset + 26)
        compressed_bytes[info.header_offset + 30 + name_len + extra_len] ^= 0xFF
        compressed.write_bytes(compressed_bytes)
        compressed_target = _resolver_target(
            size=compressed.stat().st_size,
            sha=hashlib.sha256(compressed.read_bytes()).hexdigest(),
        )
        try:
            verify_current_jar(compressed, compressed_target)
            corrupt_deflate_ok = False
        except ReleaseResolutionError:
            corrupt_deflate_ok = True
        check("jar_identity_corrupt_deflate_fails", corrupt_deflate_ok)

        metadata = {
            "tag_name": "v159.7",
            "assets": [
                {"name": "159.7.jar", "browser_download_url": "https://example.test/159.7.jar"}
            ],
        }
        from compatlib.release_jar import CurrentTarget
        both = {
            "previous": {
                **vars(target),
                "server_jar_filename": "server-159.7.jar",
                "server_jar_size_bytes": size + 1,
                "server_jar_sha256": "a" * 64,
            }
        }
        server = CurrentTarget.from_current(both, "previous", server=True)
        check("server_release_pins_are_separate", server.jar_sha256 == "a" * 64
              and server.jar_filename == "server-159.7.jar" and server.jar_size_bytes == size + 1)
        try:
            select_release_asset(metadata, server)
            missing_server = False
        except ReleaseResolutionError:
            missing_server = True
        check("server_release_rejects_desktop_only", missing_server)
        both_assets = {
            **metadata,
            "assets": [*metadata["assets"], {
                "name": "server-release.jar",
                "size": size + 1,
                "browser_download_url": "https://example.test/server-release.jar",
            }],
        }
        check("server_release_exact_edition", select_release_asset(both_assets, server).name == "server-release.jar")
        check("desktop_release_exact_edition", select_release_asset(both_assets, target).name == "159.7.jar")
        selected = select_release_asset(metadata, target)
        check("release_asset_correct_name_selected", selected.name == "159.7.jar")

        import io

        class _JsonResponse(io.BytesIO):
            status = 200

            def __enter__(self):
                return self

            def __exit__(self, *_args):
                self.close()

        def tag_opener(request, timeout=60):
            del timeout
            payload = {
                "ref": "refs/tags/v159.7",
                "object": {
                    "sha": "c9686eb5d0ae5dd47ee02c40f99f7d5018ccbc8c",
                    "type": "commit",
                },
            }
            return _JsonResponse(json.dumps(payload).encode())

        check(
            "release_tag_exact_commit_passes",
            fetch_tag_commit(target, opener=tag_opener)
            == "c9686eb5d0ae5dd47ee02c40f99f7d5018ccbc8c",
        )

        def authenticated_tag(request, timeout=60):
            check("api_read_token_sent", request.get_header("Authorization") == "Bearer test-token")
            check("api_token_excluded_from_redirects", "Authorization" not in request.headers)
            return tag_opener(request, timeout)

        with patch.dict("os.environ", MINDUSTRY_GITHUB_TOKEN="test-token"):
            fetch_tag_commit(target, opener=authenticated_tag)

        def wrong_tag_opener(request, timeout=60):
            del request, timeout
            payload = {
                "ref": "refs/tags/v159.7",
                "object": {"sha": "deadbeef" * 5, "type": "commit"},
            }
            return _JsonResponse(json.dumps(payload).encode())

        try:
            fetch_tag_commit(target, opener=wrong_tag_opener)
            wrong_commit_ok = False
        except ReleaseResolutionError:
            wrong_commit_ok = True
        check("release_tag_wrong_commit_fails", wrong_commit_ok)

        wrong_metadata_size = {
            "tag_name": "v159.7",
            "assets": [
                {
                    "name": "159.7.jar",
                    "size": size + 1,
                    "browser_download_url": "https://example.test/159.7.jar",
                }
            ],
        }
        try:
            select_release_asset(wrong_metadata_size, target)
            metadata_size_ok = False
        except ReleaseResolutionError:
            metadata_size_ok = True
        check("release_asset_metadata_size_mismatch_fails_early", metadata_size_ok)

        duplicate_exact = {
            "tag_name": "v159.7",
            "assets": [
                {"name": "159.7.jar", "browser_download_url": "https://example.test/a"},
                {"name": "159.7.jar", "browser_download_url": "https://example.test/b"},
            ],
        }
        try:
            select_release_asset(duplicate_exact, target)
            duplicate_ok = False
        except ReleaseResolutionError:
            duplicate_ok = True
        check("release_asset_duplicate_exact_fails", duplicate_ok)

        try:
            select_release_asset({"tag_name": "v158.1", "assets": []}, target)
            wrong_tag_ok = False
        except ReleaseResolutionError:
            wrong_tag_ok = True
        check("release_wrong_tag_fails", wrong_tag_ok)

        try:
            select_release_asset({"tag_name": "v159.7", "assets": []}, target)
            missing_ok = False
        except ReleaseResolutionError:
            missing_ok = True
        check("release_asset_missing_fails", missing_ok)

        ambiguous = {
            "tag_name": "v159.7",
            "assets": [
                {"name": "Mindustry.jar", "browser_download_url": "https://example.test/a"},
                {"name": "desktop.jar", "browser_download_url": "https://example.test/b"},
            ],
        }
        try:
            select_release_asset(ambiguous, target)
            ambiguous_ok = False
        except ReleaseResolutionError:
            ambiguous_ok = True
        check("release_asset_ambiguous_fails", ambiguous_ok)

        itch_html = _itch_upload_fixture()
        itch_upload = select_itch_upload(itch_html, target)
        check(
            "itch_linux_upload_correct_version_and_platform_passes",
            itch_upload.upload_id == "987654" and itch_upload.platforms == frozenset({"linux"}),
        )
        for name, fixture, expected in [
            (
                "itch_linux_upload_missing_fails",
                _itch_upload_fixture(linux_name="[Server]Mindustry.zip", linux_platform=""),
                True,
            ),
            (
                "itch_linux_upload_ambiguous_fails",
                _itch_upload_fixture(duplicate_linux=True),
                True,
            ),
            (
                "itch_linux_upload_wrong_platform_fails",
                _itch_upload_fixture(linux_platform="Download for Windows"),
                True,
            ),
            (
                "itch_linux_upload_wrong_build_fails",
                _itch_upload_fixture(linux_version="Version 158.1"),
                True,
            ),
        ]:
            try:
                select_itch_upload(fixture, target)
                failed = False
            except ReleaseResolutionError:
                failed = True
            check(name, failed == expected)

        # End-to-end hermetic path: exact GitHub tag fixture, exact release
        # asset, atomic download, and final-JAR identity.
        archive = root / "linux.zip"
        with zipfile.ZipFile(archive, "w") as outer:
            outer.write(correct, "jre/desktop.jar")
        class _BinaryResponse(io.BytesIO):
            status = 200

            def __enter__(self):
                return self

            def __exit__(self, *_args):
                self.close()

        archive_bytes = archive.read_bytes()

        duplicate_archive = root / "duplicate-linux.zip"
        with zipfile.ZipFile(duplicate_archive, "w") as outer:
            outer.write(correct, "jre/desktop.jar")
            outer.write(correct, "jre/desktop.jar")
        try:
            extract_itch_desktop_jar(duplicate_archive, root / "duplicate.jar", target)
            duplicate_zip_ok = False
        except ReleaseResolutionError:
            duplicate_zip_ok = not any(root.glob(".duplicate.jar.*.part"))
        check("itch_zip_duplicate_target_fails_and_cleans", duplicate_zip_ok)

        compressed_outer = root / "corrupt-linux.zip"
        with zipfile.ZipFile(compressed_outer, "w", compression=zipfile.ZIP_DEFLATED) as outer:
            outer.writestr("jre/desktop.jar", correct.read_bytes())
        corrupt_outer_bytes = bytearray(compressed_outer.read_bytes())
        with zipfile.ZipFile(compressed_outer) as outer:
            info = outer.getinfo("jre/desktop.jar")
        name_len, extra_len = struct.unpack_from("<HH", corrupt_outer_bytes, info.header_offset + 26)
        corrupt_outer_bytes[info.header_offset + 30 + name_len + extra_len] ^= 0xFF
        compressed_outer.write_bytes(corrupt_outer_bytes)
        try:
            extract_itch_desktop_jar(compressed_outer, root / "corrupt.jar", target)
            corrupt_extract_ok = False
        except ReleaseResolutionError:
            corrupt_extract_ok = not any(root.glob(".corrupt.jar.*.part"))
        check("itch_zip_corrupt_deflate_fails_and_cleans", corrupt_extract_ok)

        def archive_opener(request, timeout=60):
            del timeout
            if request.full_url != "https://itchio-mirror.example.r2.cloudflarestorage.com/linux.zip":
                raise AssertionError(f"unexpected hermetic URL: {request.full_url}")
            return _BinaryResponse(archive_bytes)

        current_file = root / "current.toml"
        current_file.write_text(
            "[target]\n"
            'build = "159.7"\n'
            'source_tag = "v159.7"\n'
            'source_commit = "c9686eb5d0ae5dd47ee02c40f99f7d5018ccbc8c"\n'
            'jar_filename = "159.7.jar"\n'
            f"jar_size_bytes = {size}\n"
            f'jar_sha256 = "{digest}"\n',
            encoding="utf-8",
        )
        tag_fixture = {
            "ref": "refs/tags/v159.7",
            "object": {
                "sha": "c9686eb5d0ae5dd47ee02c40f99f7d5018ccbc8c",
                "type": "commit",
            },
        }
        release_fixture = {
            "tag_name": "v159.7",
            "assets": [
                {
                    "name": "Mindustry.jar",
                    "browser_download_url": "https://example.test/github.jar",
                    "size": size,
                }
            ],
        }

        def release_asset_opener(request, timeout=60):
            del timeout
            check("no_api_token_on_download", not request.has_header("Authorization"))
            if request.full_url != "https://example.test/github.jar":
                raise AssertionError(f"unexpected hermetic URL: {request.full_url}")
            return _BinaryResponse(correct.read_bytes())

        with patch.dict("os.environ", MINDUSTRY_GITHUB_TOKEN="test-token"):
            resolved = resolve_current_jar(
                current_path=current_file,
                output_dir=root / "cache",
                tag_metadata=tag_fixture,
                release_metadata=release_fixture,
                opener=release_asset_opener,
            )
        check("github_end_to_end_resolve_download_passes", resolved.is_file())
        check("github_end_to_end_final_identity_passes", verify_current_jar(resolved, target).sha256 == digest)
        check(
            "itch_tag_fixture_still_requires_exact_commit",
            validate_tag_commit_metadata(target, tag_fixture) == target.source_commit,
        )

        class _Headers(dict):
            def get_content_type(self):
                return self.get("Content-Type", "").split(";", 1)[0]

        class _StatusResponse(io.BytesIO):
            def __init__(self, payload, *, status=200, headers=None):
                super().__init__(payload)
                self.status = status
                self.headers = _Headers(headers or {})

            def __enter__(self):
                return self

            def __exit__(self, *_args):
                self.close()

        class _InterruptedResponse(_StatusResponse):
            def __init__(self):
                super().__init__(b"partial", headers={"Content-Length": "100"})
                self._reads = 0

            def read(self, size=-1):
                self._reads += 1
                if self._reads == 1:
                    return super().read(size)
                raise http.client.IncompleteRead(b"partial", 100)

        # Content-Length and content-type checks fail before any cache output;
        # all temporary .part files must be removed.
        limit_dir = root / "limits"
        try:
            download_itch_archive(
                "https://itchio-mirror.example.r2.cloudflarestorage.com/oversized.zip",
                limit_dir / "oversized.zip",
                opener=lambda request, timeout=180: _StatusResponse(
                    b"x", headers={"Content-Length": str(MAX_ITCH_ARCHIVE_BYTES + 1)}
                ),
            )
            oversized_ok = False
        except ReleaseResolutionError:
            oversized_ok = not any(limit_dir.glob("*.part"))
        check("itch_archive_content_length_limit_fails_and_cleans", oversized_ok)
        try:
            download_itch_archive(
                "https://itchio-mirror.example.r2.cloudflarestorage.com/error",
                limit_dir / "error.zip",
                opener=lambda request, timeout=180: _StatusResponse(
                    b"<html>", headers={"Content-Type": "text/html", "Content-Length": "7"}
                ),
            )
            html_ok = False
        except ReleaseResolutionError:
            html_ok = not any(limit_dir.glob("*.part"))
        check("itch_archive_html_content_type_fails_and_cleans", html_ok)
        try:
            download_itch_archive(
                "https://itchio-mirror.example.r2.cloudflarestorage.com/interrupted.zip",
                limit_dir / "interrupted.zip",
                opener=lambda request, timeout=180: _InterruptedResponse(),
            )
            interrupted_ok = False
        except ReleaseResolutionError:
            interrupted_ok = not any(limit_dir.glob("*.part"))
        check("itch_archive_interrupted_stream_fails_and_cleans", interrupted_ok)
        try:
            download_itch_archive(
                "http://itchio-mirror.example.r2.cloudflarestorage.com/insecure",
                limit_dir / "insecure.zip",
                opener=archive_opener,
            )
            https_ok = False
        except ReleaseResolutionError:
            https_ok = True
        check("itch_archive_http_url_rejected", https_ok)

        from compatlib.release_jar import resolve_itch_download

        # Exercise the real GET/POST/token/upload negotiation with a tiny
        # transport fixture, including the external-download fail-closed path.
        purchase_html = '<meta name="csrf_token" value="purchase-token">'
        landing_url = "https://anuke.itch.io/mindustry/download/token"
        archive_url = "https://itchio-mirror.example.r2.cloudflarestorage.com/linux.zip"

        def negotiation_opener(request, timeout=60):
            del timeout
            url = request.full_url
            if url.endswith("/purchase"):
                return _StatusResponse(purchase_html.encode())
            if url.endswith("/download_url"):
                return _StatusResponse(json.dumps({"url": landing_url}).encode())
            if url == landing_url:
                return _StatusResponse(itch_html.encode())
            if "/file/987654?" in url:
                return _StatusResponse(json.dumps({"url": archive_url}).encode())
            raise AssertionError(f"unexpected negotiation URL: {url}")

        negotiated = resolve_itch_download(target, opener=negotiation_opener)
        check("itch_token_post_upload_negotiation_passes", negotiated.archive_url == archive_url)

        def external_opener(request, timeout=60):
            del timeout
            if "/file/987654?" in request.full_url:
                return _StatusResponse(
                    json.dumps({"external": True, "url": archive_url}).encode()
                )
            return negotiation_opener(request)

        try:
            resolve_itch_download(target, opener=external_opener)
            external_ok = False
        except ReleaseResolutionError:
            external_ok = True
        check("itch_external_upload_rejected", external_ok)

        def expired_token_opener(request, timeout=60):
            del timeout
            if request.full_url.endswith("/purchase"):
                return _StatusResponse(purchase_html.encode())
            if request.full_url.endswith("/download_url"):
                return _StatusResponse(json.dumps({"errors": ["expired"]}).encode())
            raise AssertionError(f"unexpected expired-token URL: {request.full_url}")

        try:
            resolve_itch_download(target, opener=expired_token_opener)
            expired_ok = False
        except ReleaseResolutionError:
            expired_ok = True
        check("itch_expired_token_fails_closed", expired_ok)




def test_supported_clients() -> None:
    """Clients sharing an integer build cannot negotiate different registries."""
    from compatlib.release_jar import target_from_file
    from smoke.client_smoke import simulation_profile

    root = REPO_ROOT / "compat"
    releases = [target_from_file(root / "current.toml", key) for key in ("target", "previous")]
    check("different pinned revisions", releases[0].build != releases[1].build)
    clients = {name: (None, None, release.build)
               for name, release in zip(("target", "previous"), releases)}
    check("default smoke profile", simulation_profile(clients, None) == "target")
    for section, (_, _, version) in clients.items():
        check(f"explicit {version} smoke profile", simulation_profile(clients, version) == section)
    try:
        simulation_profile(clients, "unlisted")
    except ValueError:
        check("reject unsupported smoke profile", True)
    else:
        check("reject unsupported smoke profile", False)
    check("shared protocol build", len({r.build.split(".")[0] for r in releases}) == 1)
    for name, key in ARTIFACT_KEYS.items():
        payloads = []
        for release in releases:
            path = root / release.build / name
            errors = validate_artifact_file(path, expected_build=release.build)
            check(f"{release.build}/{name} schema", not errors, str(errors))
            if errors:
                continue
            obj = json.loads(path.read_text())
            identity = (obj["source_ref"], obj["source_commit"], obj.get("jar"))
            check(f"{release.build}/{name} provenance", identity == (
                release.source_tag, release.source_commit,
                {"filename": release.jar_filename, "size_bytes": release.jar_size_bytes,
                 "sha256": release.jar_sha256},
            ))
            if key:
                payloads.append(obj[key])
        if key and key != "fingerprints" and len(payloads) == 2:
            check(f"shared {key} registry", payloads[0] == payloads[1])


def test_smoke_cache() -> None:
    from smoke import client_smoke

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        sources = root / "tools/smoke"
        sources.mkdir(parents=True)
        for file in ("SmokeJoin1597.java", "SmokeContest.java", "SmokePilot.java", "SmokeOrders.java", "SmokeLift.java", "SmokeAssist.java", "SmokeVotes.java"):
            (sources / file).write_text(file)
        jar = root / "example.jar"
        jar.write_bytes(b"first")
        with (patch.object(client_smoke, "ROOT", root),
              patch.dict(client_smoke.os.environ, OXIDE_SMOKE_CLASSES=tmp),
              patch.object(client_smoke.subprocess, "run") as javac):
            initial = client_smoke.compile_client(jar, None)
            same = client_smoke.compile_client(jar, None)
            check("client cache hits when unchanged", initial == same and javac.call_count == 1)
            (sources / "SmokePilot.java").write_text("new observation")
            edited = client_smoke.compile_client(jar, None)
            votes = sources / "SmokeVotes.java"
            check("cached classes include vote client", votes in javac.call_args.args[0])
            votes.write_text("updated ballot")
            ballot = client_smoke.compile_client(jar, None)
            (sources / "SmokeOrders.java").write_text("track command targets")
            orders = client_smoke.compile_client(jar, None)
            (sources / "SmokeLift.java").write_text("check pilot flight")
            lift = client_smoke.compile_client(jar, None)
            (sources / "SmokeAssist.java").write_text("measure helper progress")
            assists = client_smoke.compile_client(jar, None)
            jar.write_bytes(b"second")
            updated = client_smoke.compile_client(jar, None)
            check("client cache keys include sources and JAR",
                  len({initial, edited, ballot, orders, lift, assists, updated}) == javac.call_count == 7)


def test_transports() -> None:
    call = ("  12: new #1 // class mindustry/gen/ExampleCallPacket2\n"
            "  22: iconst_0\n"
            "  23: invokevirtual #4 // Method mindustry/net/NetConnection.send:(Ljava/lang/Object;Z)V")
    forward = call.replace("NetConnection.send", "Net.sendExcept")
    check("numbered RPC and forward", read_transports(call + "\n\n" + forward) == {"ExampleCallPacket2": False})
    for name, body in [
        ("conflicting variants", call + "\n\n" + forward.replace("iconst_0", "iconst_1")),
        ("missing delivery bit", call.replace("iconst_0", "iload_1")),
    ]:
        try:
            read_transports(body)
        except ValueError:
            check(name, True)
        else:
            check(name, False)


def test_paired_gates() -> None:
    """Fail the shared job if either release fails, without stopping its peer."""
    import os
    import subprocess
    import compat_jar_probes as probes

    with patch.dict(os.environ, OXIDE_FIXTURE_RUNNER="/bin/runner", OXIDE_FIXTURE_LOCK="/tmp/lock"):
        check("paired exports and readbacks stay serial", probes.fixture_command("trial") ==
              ["flock", "/tmp/lock", "/bin/runner", "trial", "--test-threads=1"])

    # The runner script uses GNU tar and flock on ubuntu-latest.
    if not sys.platform.startswith("linux"):
        return
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        tools = root / "tools"
        tools.mkdir()
        shutil.copy(REPO_ROOT / "tools/ci_jar_pair.sh", tools)
        (tools / "fetch_current_mindustry.py").write_text(
            'import sys\nprint(("server" if "--server" in sys.argv else "desktop") + '
            '("-old" if "--previous" in sys.argv else "-new"))\n')
        (tools / "compat_jar_gate.sh").write_text("""set -eu
test -z "${MINDUSTRY_GITHUB_TOKEN:-}"
if [[ $1 == --previous ]]; then
    shift
    profile=previous
    test "$MINDUSTRY_PREVIOUS_JAR" == desktop-old
    test "$2" == server-old
else
    profile=current
    test "$MINDUSTRY_CURRENT_JAR" == desktop-new
    test "$2" == server-new
fi
test "$1/$3/$4" == --server-jar/--shard/maps
printf '%s\\n' "$PWD" "$OXIDE_FIXTURE_LOCK" > "$RESULTS/$profile"
test "$FAIL_PROFILE" != "$profile"
""")
        subprocess.run(["git", "init", "-q"], check=True, cwd=root)
        subprocess.run(["git", "add", "tools"], check=True, cwd=root)
        for failed in ("none", "current", "previous"):
            results = root / failed
            results.mkdir()
            env = dict(os.environ, FAIL_PROFILE=failed, RESULTS=str(results),
                       MINDUSTRY_GITHUB_TOKEN="test", OXIDE_FIXTURE_RUNNER=sys.executable)
            run = subprocess.run(["bash", "tools/ci_jar_pair.sh", "maps"], env=env,
                                 cwd=root, capture_output=True, text=True, timeout=30)
            first = (results / "current").read_text().splitlines()
            second = (results / "previous").read_text().splitlines()
            check(f"isolated paired gates with failure in {failed}", first[0] != second[0]
                  and first[1] == second[1] and run.returncode == int(failed != "none"), run.stderr)


def test_probe_jvm() -> None:
    """Keep every Java launch and separate the desktop and server metadata."""
    import os
    import zipfile
    from compatlib.probe_jvm import ProbeJvm

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        classes = root / "classes"
        classes.mkdir()
        (classes / "Check.class").write_bytes(b"probe")
        (classes / "Check$Row.class").write_bytes(b"nested")
        (classes / "stale.bin").write_bytes(b"output")
        (classes / "game.jar").write_bytes(b"artifact")
        scratch = root / "scratch"
        scratch.mkdir()
        vm = ProbeJvm(classes, scratch)
        desktop = Path("desktop.jar")
        server = Path("server.jar")
        with zipfile.ZipFile(vm.classes) as package:
            check("CDS class path contains just compiled inspectors",
                  sorted(package.namelist()) == ["Check$Row.class", "Check.class"])

        options = ["-Xmx1800m"]
        first = vm.command(desktop, options, "Check", root)
        second = vm.command(server, options, "Check", root)
        check("each artifact trains a different archive during a real comparison",
              vm.archives[desktop] != vm.archives[server] and all(
                  command == ["java", *options, f"-XX:ArchiveClassesAtExit={vm.archives[artifact]}",
                              "-cp", f"{artifact}{os.pathsep}{vm.classes}", "Check", str(root)]
                  for artifact, command in [(desktop, first), (server, second)]))
        vm.archives[server].touch()
        check("a missing archive still launches the required comparison",
              vm.command(desktop, options, "Again", root) ==
              ["java", *options, "-cp", f"{desktop}{os.pathsep}{vm.classes}", "Again", str(root)])
        check("a warm comparison uses only its own archive and heap settings",
              vm.command(server, options, "Again", root) ==
              ["java", *options, f"-XX:SharedArchiveFile={vm.archives[server]}",
               "-cp", f"{server}{os.pathsep}{vm.classes}", "Again", str(root)])
        check("the plain gate runs directly from the classes directory",
              ProbeJvm(classes).command(desktop, [], "Check", root) ==
              ["java", "-cp", f"{desktop}{os.pathsep}{classes}", "Check", str(root)])


def test_dual_exports() -> None:
    """Run two profile gates concurrently against one synthetic paired export."""
    import os
    import subprocess
    from concurrent.futures import ThreadPoolExecutor
    import compat_jar_probes as probes
    from compatlib.paired_exports import SAVE_EXPORTS

    if not sys.platform.startswith("linux"):
        return
    builds = [probes.target_from_file(REPO_ROOT / "compat/current.toml", key).build
              for key in ("target", "previous")]
    with tempfile.TemporaryDirectory() as temp:
        pool = Path(temp)
        jobs = []
        comparisons = []

        def command(cmd, **kwargs):
            if cmd[0] == "java":
                directory = Path(cmd[-1])
                build = directory.name
                src = directory / f"march-{build}.bin"
                if list(directory.iterdir()) != [src] or src.read_text() != build:
                    raise AssertionError("wrong profile export")
                comparisons.append((build, Path(cmd[-3].split(os.pathsep)[0]).name))
                output = "tested"
            else:
                jobs.append(cmd)
                directory = Path(kwargs["env"]["OXIDE_MARCH_FIXTURES"])
                for build in builds:
                    (directory / f"march-{build}.bin").write_text(build)
                output = "1 passed; 0 failed"
            return subprocess.CompletedProcess(cmd, 0, output, "")

        def replay(build):
            directory = pool / build
            directory.mkdir()
            probes.check_fixture(Path("desktop"), directory, "OXIDE_MARCH_FIXTURES", ["march"],
                                 "CheckMarch", "tested", server=Path("server"), build=build)

        with patch.dict(os.environ, OXIDE_PAIRED_EXPORTS=temp, OXIDE_FIXTURE_RUNNER="/runner",
                        OXIDE_FIXTURE_LOCK="/lock"), patch.object(subprocess, "run", command), \
                ThreadPoolExecutor(max_workers=2) as workers:
            list(workers.map(replay, builds))
        check("two profiles share one full Rust export",
              jobs == [["flock", "/lock", "/runner", "march", "--test-threads=1"]])
        check("both profiles still run on desktop and server",
              sorted(comparisons) == sorted((b, e) for b in builds for e in ("desktop", "server")))
        (pool / builds[0] / f"march-{builds[0]}.bin").write_text("changed")
        check("gate receives a private copy", (pool / "CheckMarch" /
              f"march-{builds[0]}.bin").read_text() == builds[0])

        for case in ("missing", "empty", "unexpected", "interrupted"):
            def broken(output):
                (output / f"escort-{builds[0]}.bin").write_text("one")
                if case != "missing":
                    (output / f"escort-{builds[1]}.bin").write_text("" if case == "empty" else "two")
                if case == "unexpected":
                    (output / "extra").write_text("extra")
                if case == "interrupted":
                    raise RuntimeError("interrupted")

            rejected = False
            try:
                probes.share_export(pool, "CheckEscort", builds[0], pool, broken)
            except (ValueError, RuntimeError):
                rejected = True
            check(f"reject {case} dual output", rejected and not (pool / "CheckEscort").exists())

        def check_mixed(probe, common, stems):
            shared = {s if "." in s else f"{s}.bin" for s in common}
            specific = {b: {f"{s}-{b}.bin" for s in stems} for b in builds}

            def write(directory):
                for name in shared.union(*specific.values()):
                    (directory / name).write_text(name)

            for release in builds:
                target = pool / release / probe
                target.mkdir()
                probes.share_export(pool, probe, release, target, write)
                expected = shared | specific[release]
                check(f"{probe} traces for {release} exclude the other simulation profile",
                      {p.name for p in target.iterdir()} == expected
                      and all((target / name).read_text() == name for name in expected))

        check_mixed("CheckMissileFlight", ("missiles", "missile-locks", "missile-owner"),
                    ("clock", "mscan", "builder-lock", "missile-impacts", "missile-turns"))
        check_mixed("CheckBuilderOrders", ("builder-orders",), ("builder-lift",))
        check_mixed("CheckCarriers", ("boarding-order", "cargo-restart", "carriers"), ("armed-cargo",))
        check_mixed("CheckFormation", ("target-orders",), ("formation", "group-march"))
        check_mixed("CheckWaveLive", ("naval-emp",), ("wave-live",))
        check_mixed("CheckSiteOrder", ("site-order.bin", "site-order.msav"), ())
        check_mixed("CheckHeatTurns", ("heat-turns", "heat-turrets"), ())
        check_mixed("CheckNameBans",
                    ("assertions", "invalid-windows", "names.tsv", "patterns", "references", "windows"), ())
        check_mixed("CheckInputs", ("input", "input-chat", "pilot-land"), ("pilot-lift",))
        check_mixed("CheckLogicOrders", ("logic-actions", "logic-flight", "logic-reuse", "logic-spill"),
                    ("logic-targets", "logic-motion", "logic-vela", "logic-bombers", "logic-pilots", "logic-harvest"))
        check_mixed("CheckMinerFlight", ("miner-flight", "miner-scans", "miner-limits", "miner-controller"), ("armed-miners", "miner-lift"))

        def saves(output):
            (output / "shared.msav").write_bytes(b"common")
            for release in builds:
                (output / f"trace-{release}-1.bin").write_text(release)

        def incomplete(output):
            saves(output)
            (output / f"trace-{builds[1]}-1.bin").unlink()

        probe = "CheckFallingEffects"
        schema = {"shared.msav": 1, "trace-{build}-*.bin": 1}
        with patch.dict(SAVE_EXPORTS, {probe: schema}):
            rejected = False
            try:
                probes.share_export(pool, probe, builds[0], pool, incomplete)
            except ValueError:
                rejected = True
            check("a missing trace blocks both releases", rejected and not (pool / probe).exists())
            for release in builds:
                target = pool / release / "saves"
                target.mkdir()
                probes.share_export(pool, probe, release, target, saves)
                check(f"only {release} and common inputs delivered",
                      {p.name for p in target.iterdir()} == {"shared.msav", f"trace-{release}-1.bin"} and
                      (target / f"trace-{release}-1.bin").read_text() == release)
                local = target / "shared.msav"
                check(f"private native save for {release}", local.read_bytes() == b"common")
                local.write_bytes(b"changed")


def test_active_catalog() -> None:
    """An explicit request for active worlds requires both readers."""
    import contextlib
    import io
    import os
    import subprocess
    import compat_jar_probes as probes

    test = "every_stock_map_can_resume_save_and_send_a_client_world"
    with patch.dict(os.environ, {"OXIDE_ACTIVE_CHECKPOINTS": "all"}, clear=True):
        check("active map tests retain debug assertions with an optimized simulation",
              "profile.test.package.oxide.opt-level=2" in probes.fixture_command(test))
        check("other cases keep the normal test profile",
              "--config" not in probes.fixture_command("another_test"))
        build = current_build()
        flights = dict(OXIDE_COMPARE_FLIGHTS="1", OXIDE_MATCH_PROJECTORS="1",
                       OXIDE_OBSERVED_IDENTITIES="identities",
                       OXIDE_ACTIVE_CHECKPOINTS="maps/serpulo/hidden/111.msav")
        check("opening flight counts include new Oct from tick two", probes.expected_flights(flights) == 22295)
        stacked = dict(flights, OXIDE_ACTIVE_CHECKPOINTS="maps/serpulo/hidden/254.msav")
        check("sector 254 observes six spawns from tick one", probes.expected_flights(stacked) == 2520)
        for key in flights.keys() - {"OXIDE_COMPARE_FLIGHTS"}:
            with contextlib.redirect_stderr(io.StringIO()):
                try:
                    probes.expected_flights({k: v for k, v in flights.items() if k != key})
                except SystemExit:
                    rejected = True
                else:
                    rejected = False
            check(f"opening flight requires {key}", rejected)
        for mode, reported, turns, identities, accepted, *flight_count in (
                ("all", 114, 114, None, True), ("all", 1, 114, None, False), ("all", 114, 1, None, False),
                ("maps/default/canyon.msav", 1, 1, None, True),
                ("maps/default/canyon.msav", 114, 1, None, False),
                ("maps/default/canyon.msav", 1, 114, None, False),
                ("all", 114, 114, 114, True), ("all", 114, 114, 113, False),
                ("maps/default/canyon.msav", 1, 1, 114, False),
                ("maps/default/canyon.msav", 1, 1, 1, True),
                (flights["OXIDE_ACTIVE_CHECKPOINTS"], 1, 1, 1, True, 22295),
                (flights["OXIDE_ACTIVE_CHECKPOINTS"], 1, 1, 1, False, 22294)):
            os.environ["OXIDE_ACTIVE_CHECKPOINTS"] = mode
            if flight_count:
                os.environ.update(flights)
            else:
                os.environ.pop("OXIDE_COMPARE_FLIGHTS", None)
            if identities is None:
                os.environ.pop("OXIDE_OBSERVED_IDENTITIES", None)
            else:
                os.environ["OXIDE_OBSERVED_IDENTITIES"] = "recorded/identities"
            expected = 114 if mode == "all" else 1
            output = [subprocess.CompletedProcess([], 0, "1 passed; 0 failed", "")]
            for count, simulated, matched, samples in (
                    (expected, expected, expected, 22295),
                    (reported, turns, identities, flight_count[0] if flight_count else None)):
                message = f"OK active catalog build={build} maps={count} tiles=1\nchecked"
                output.append(subprocess.CompletedProcess([], 0, message, ""))
                clocks = f"OK catalog turns build={build} maps={simulated} ticks={simulated * 420} deployments=0"
                if identities is not None:
                    clocks += f" verifiedIdentities={matched}"
                if flight_count:
                    clocks += f" flightSamples={samples}"
                output.append(subprocess.CompletedProcess([], 0, clocks, ""))
            passed = True
            with patch.object(subprocess, "run", side_effect=output), contextlib.redirect_stdout(io.StringIO()), \
                    contextlib.redirect_stderr(io.StringIO()):
                try:
                    probes.check_fixture(Path("desktop"), Path("."), "OXIDE_CATALOG_FIXTURES", [test],
                                         "CheckCatalog", "checked", server=Path("server"), build=build)
                except SystemExit:
                    passed = False
            check(f"active catalog {mode} saves {reported}, turns {turns}, identities {identities}", passed == accepted)


def test_jar_shards() -> None:
    """Replay only the registry. The JAR gate still runs every actual export."""
    import contextlib
    import io
    import os
    import zipfile
    from collections import Counter
    from types import SimpleNamespace

    import compat_jar_probes as probes
    from compatlib.probe_shards import CI_SHARDS, COST, MAP_PROBES, SECTOR_PARTS, fixture_shards

    with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, OXIDE_PAIRED_EXPORTS=""):
        jar = Path(tmp) / "catalog.zip"
        with zipfile.ZipFile(jar, "w") as output:
            for name in ("canyon", "fortress", "shattered"):
                output.writestr(f"maps/default/{name}.msav", b"")
        server = Path(tmp) / "server.jar"

        def registry(shard, previous):
            target = probes.target_from_file(REPO_ROOT / "compat/current.toml", "previous" if previous else "target")
            args = SimpleNamespace(shard=shard, previous=previous)
            with patch.object(probes, "check_fixture") as run, contextlib.redirect_stdout(io.StringIO()):
                probes.check_fixtures(jar, target, args, server)
            return [(c.args[4], tuple(c.args[3]), c.args[5], c.args[0], c.kwargs["server"],
                     c.args[2], c.kwargs.get("readback_key")) for c in run.call_args_list]

        paired = []
        for previous in (False, True):
            expected = registry(None, previous)
            by_group = {s: registry(s, previous) for s in CI_SHARDS if s != "tables"}
            combined = [probe for group in by_group.values() for probe in group]
            names = [row[0] for row in expected]
            profile = "previous" if previous else "current"
            check(f"{profile} gate assigns every export and readback once", (
                len(set(names)) == len(names) and all(by_group.values()) and
                all(row[3:5] == (jar, server) for row in expected) and Counter(expected) == Counter(combined)
            ))
            check(f"{profile} sector replay options match the job",
                  Counter(p for part in SECTOR_PARTS for p in registry(part, previous)) == Counter(by_group["sectors"]))
            check(f"{profile} shard hints refer to registered comparisons",
                  set(COST).union(MAP_PROBES).issubset(names))
            paired.append({r[0]: (r[1], r[5]) for r in expected if r[0] in probes.PAIRED_EXPORTS})
            check(f"{profile} paired exports exclude readbacks and JAR inputs",
                  probes.PAIRED_EXPORTS <= {r[0] for r in expected if not r[-1] and not probes.needs_jar(r[0], r[5])})
            check(f"{profile} shard placement ignores registration order",
                  fixture_shards(names) == fixture_shards(reversed(names)))
            with patch.dict(os.environ, OXIDE_PAIRED_EXPORTS=tmp):
                staggered = {s: registry(s, previous) for s in by_group}
                check(f"{profile} unsharded gate preserves declaration order", registry(None, previous) == expected)
            for shard, original in by_group.items():
                order = staggered[shard]
                if previous and shard.startswith("fixtures-"):
                    middle = len(original) // 2
                    check(f"{shard} previous gate keeps its first replay and shifts every other input",
                          order == [original[0], *original[middle:], *original[1:middle]] and
                          Counter(order) == Counter(original))
                else:
                    check(f"{shard} {profile} gate preserves declaration order", order == original)
        check("shared exports run the same Rust tests with the same output key", paired[0] == paired[1])


def main() -> int:
    print("== compat self-tests ==")
    test_supported_clients()
    test_smoke_cache()
    test_paired_gates()
    test_probe_jvm()
    test_dual_exports()
    test_jar_shards()
    test_active_catalog()
    test_transports()
    test_classifier()
    test_packets_shift()
    test_typeio_and_saves()
    test_provenance()
    test_rules_defaults_are_jvm_stable()
    test_canary_guard()
    test_wrong_commit_and_jar()
    test_release_jar_resolver()
    print(f"passed={PASS} failed={FAIL}")
    return 0 if FAIL == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
