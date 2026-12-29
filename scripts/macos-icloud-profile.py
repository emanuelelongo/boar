#!/usr/bin/env python3
"""Validate a Boar Note provisioning profile and emit its signing entitlements."""
import datetime
import hashlib
import pathlib
import plistlib
import re
import subprocess
import sys

profile_path, identity, app, output = sys.argv[1:]
profile = plistlib.loads(subprocess.check_output(["security", "cms", "-D", "-i", profile_path]))
bundle = plistlib.loads((pathlib.Path(app) / "Contents" / "Info.plist").read_bytes())["CFBundleIdentifier"]
team = profile["TeamIdentifier"][0]
source = profile["Entitlements"]
container = "iCloud.app.boarnote"
identities = subprocess.check_output(["security", "find-identity", "-v", "-p", "codesigning"], text=True)
matches = [
    signature for signature, name in re.findall(r'([A-F0-9]{40}) "([^"]+)"', identities)
    if identity in (signature, name) and name.startswith("Developer ID Application:") and name.endswith(f"({team})")
]
certificates = {hashlib.sha1(cert).hexdigest().upper() for cert in profile["DeveloperCertificates"]}
environment = source.get("com.apple.developer.icloud-container-environment", [])
if isinstance(environment, str):
    environment = [environment]
services = source.get("com.apple.developer.icloud-services", [])
if (not profile.get("ProvisionsAllDevices") or not certificates.intersection(matches)
        or profile["ExpirationDate"].replace(tzinfo=datetime.timezone.utc) <= datetime.datetime.now(datetime.timezone.utc)
        or source.get("com.apple.application-identifier") != f"{team}.{bundle}"
        or source.get("com.apple.developer.team-identifier") != team
        or container not in source.get("com.apple.developer.icloud-container-identifiers", [])
        or (services != "*" and "CloudKit" not in services)
        or "Production" not in environment):
    sys.exit(f"Expected a valid Developer ID CloudKit profile for {bundle}, {container} and the signing identity.")
with open(output, "wb") as file:
    plistlib.dump({
        "com.apple.application-identifier": f"{team}.{bundle}",
        "com.apple.developer.team-identifier": team,
        "com.apple.developer.icloud-container-identifiers": [container],
        "com.apple.developer.icloud-services": ["CloudKit"],
        "com.apple.developer.icloud-container-environment": "Production",
    }, file)
