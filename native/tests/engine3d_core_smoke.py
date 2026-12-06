#!/usr/bin/env python3
"""通过正式C ABI验证3D创建、编辑、重开及旧2D缺省创建；只使用新建临时目录。"""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid


def call(process, op, params, project=None, revision=None):
    request = {"protocolVersion": "1.1", "requestId": str(uuid.uuid4()), "op": op, "params": params}
    if project is not None:
        request["projectId"] = project
    if revision is not None:
        request["expectedRevision"] = revision
    process.stdin.write(json.dumps(request, ensure_ascii=False, separators=(",", ":")) + "\n")
    process.stdin.flush()
    line = process.stdout.readline()
    if not line:
        raise RuntimeError(f"{op}: driver closed: {process.stderr.read()}")
    value = json.loads(line)
    if not value.get("ok"):
        process.stdin.close()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
        diagnostics = process.stderr.read()
        raise RuntimeError(f"{op}: {value.get('error')}\n{diagnostics}")
    return value["data"]


def create(process, directory, mode=None):
    params = {"directory": directory, "name": "D1 自有工程", "projectId": str(uuid.uuid4()),
              "defaultSceneId": str(uuid.uuid4()), "settingsId": str(uuid.uuid4())}
    if mode is not None:
        params["authoringMode"] = mode
    return call(process, "project.create", params)


def start(driver, root):
    return subprocess.Popen([str(driver), str(root)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, text=True, encoding="utf-8")


def exercise(driver, root):
    process = start(driver, root)
    try:
        capability = call(process, "project.create.capabilities", {})
        assert capability["hostPlatform"] == "windows-x64", capability
        assert capability["modes"]["3d"]["available"] is True, capability
        catalog = call(process, "schema.catalog.list", {"after": None, "limit": 100})
        assert any(item["kind"] == "scene3d" and item["schemaVersion"] == 1 for item in catalog["items"]), catalog
        described = call(process, "schema.describe", {"kind": "scene3d", "schemaVersion": 1})
        created = create(process, "D1Core.ggproject", "3d")
        assert created["authoringMode"] == "3d" and created["creationReceiptVersion"] == "scene3d-create/1", created
        assert created["entrySceneId"] == created["defaultSceneId"], created
        assert described["schemaHash"] == created["scene3dSchemaHash"], described
        scene = created["defaultSceneId"]
        project = created["projectId"]
        document = call(process, "document.read", {"documentId": scene}, project, "0")
        assert document["kind"] == "scene3d" and document["schemaVersion"] == 1 and document["body"]["objects"] == [], document
        obj = {"id": str(uuid.uuid4()), "name": "Ground", "kind": "static",
               "transform": {"translation": [0, -0.0, 0], "rotation": [0, 0, 0, -1], "scale": [1, 1, 1]},
               "collider": {"shape": "box", "size": [2, 1, 2]}}
        proposal = call(process, "document.propose", {"operations": [
            {"kind": "set_field", "documentId": scene, "path": "/objects", "value": [obj]}]}, project, "0")
        validated = call(process, "document.validate", {"proposalId": proposal["proposalId"],
                           "proposalHash": proposal["proposalHash"]}, project, "0")
        committed = call(process, "document.commit", {"proposalId": proposal["proposalId"],
                         "validatedHash": validated["validatedHash"]}, project, "0")
        assert committed["revision"] == "1" and committed["durable"] is True, committed
        edited = call(process, "document.read", {"documentId": scene}, project, "1")
        assert edited["body"]["objects"][0]["id"] == obj["id"], edited
        assert edited["body"]["objects"][0]["transform"]["rotation"][3] == 1, edited
        assert edited["body"]["objects"][0]["transform"]["translation"][1] == 0, edited
        call(process, "project.close", {}, project, "1")
    finally:
        if process.poll() is None:
            process.stdin.close()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
    process = start(driver, root)
    try:
        opened = call(process, "project.open", {"directory": "D1Core.ggproject", "mode": "read_write"}, None, "1")
        assert opened["headRevision"] == "1", opened
        reopened = call(process, "document.read", {"documentId": scene}, project, "1")
        assert reopened["contentHash"] == edited["contentHash"], reopened
        call(process, "project.close", {}, project, "1")
    finally:
        if process.poll() is None:
            process.stdin.close()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
    process = start(driver, root)
    try:
        legacy = create(process, "D1Legacy.ggproject")
        assert legacy["authoringMode"] == "2d", legacy
        legacy_document = call(process, "document.read", {"documentId": legacy["defaultSceneId"]}, legacy["projectId"], "0")
        assert legacy_document["kind"] == "scene" and legacy_document["schemaVersion"] == 2, legacy_document
        call(process, "project.close", {}, legacy["projectId"], "0")
    finally:
        if process.poll() is None:
            process.stdin.close()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
    return {"capability": capability, "creation": created, "editRevision": committed["revision"],
            "reopenedHash": reopened["contentHash"], "legacyKind": legacy_document["kind"],
            "legacySchema": legacy_document["schemaVersion"]}


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: engine3d_core_smoke.py <gg-core-driver> <scratch-parent>")
    driver = Path(sys.argv[1]).resolve(strict=True)
    parent = Path(sys.argv[2]).resolve(strict=True)
    root = Path(tempfile.mkdtemp(prefix="engine3d-core-", dir=parent))
    report = {"format": "gg-engine3d-core-smoke/1", "root": str(root), "result": exercise(driver, root)}
    output = root / "core-smoke.json"
    output.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
