"""Interactive Garmin Connect authentication. Keep the existing session on failure."""
from getpass import getpass
import json
import os
from pathlib import Path
import sys
import tempfile
from garminconnect import Garmin


def login():
    if not sys.stdin.isatty():
        raise SystemExit("Run login from an interactive terminal.")
    os.umask(0o077)
    directory = Path("/data/session")
    directory.mkdir(exist_ok=True, parents=True)
    email = input("Garmin email: ").strip()
    password = getpass("Garmin password: ")
    api = Garmin(email=email, password=password,
                 prompt_mfa=lambda: getpass("Garmin verification code: ").strip())
    with tempfile.TemporaryDirectory(dir=directory) as tmp:
        api.login(tmp)
        path = Path(tmp) / "garmin_tokens.json"
        tokens = json.loads(path.read_text())
        if not all(tokens.get(key) for key in ("di_token", "di_refresh_token", "di_client_id")):
            raise SystemExit("Incomplete Garmin session. Previous session unchanged.")
        path.chmod(0o600)
        path.replace(directory / path.name)
    print("Garmin login saved. Start the dashboard with docker compose up -d.")


if __name__ == "__main__":
    try:
        login()
    except Exception as exc:
        sys.exit(f"Garmin login failed ({type(exc).__name__}). Previous session unchanged.")
