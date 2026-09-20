"""Small direct Google API diagnostic. Key is read from stdin, never logged."""
import json
import http.client
import os
import sys
import time
import urllib.error
import urllib.request


def main():
    print("Temporary Gemini key on stdin (terminal echo must be disabled):", file=sys.stderr)
    key = sys.stdin.readline().strip()
    if not key:
        raise SystemExit("Missing key")
    bind_address = os.environ.get("NEKOS_GEMINI_BIND_ADDRESS", "").strip()
    if bind_address:
        class BoundHTTPSHandler(urllib.request.HTTPSHandler):
            def https_open(self, request):
                def connection(host, **kwargs):
                    return http.client.HTTPSConnection(host, source_address=(bind_address, 0), **kwargs)
                return self.do_open(connection, request, context=self._context)
        urllib.request.install_opener(urllib.request.build_opener(BoundHTTPSHandler()))
    print(json.dumps({"network_mode": "existing_project_bind" if bind_address else "default"}), flush=True)

    def probe(label, path, payload=None):
        started = time.monotonic()
        request = urllib.request.Request(
            "https://generativelanguage.googleapis.com/" + path,
            data=None if payload is None else json.dumps(payload).encode(),
            headers={"x-goog-api-key": key, "Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(request, timeout=35) as response:
                status, raw = response.status, response.read().decode()
        except urllib.error.HTTPError as error:
            status, raw = error.code, error.read().decode()
        except Exception as error:
            print(json.dumps({"probe": label, "transport_error": str(error).replace(key, "[REDACTED]")} ), flush=True)
            return {}
        try:
            body = json.loads(raw)
        except ValueError:
            body = {"non_json": raw[:500]}
        result = {"probe": label, "http_status": status, "duration_ms": round((time.monotonic()-started)*1000)}
        if "models" in body:
            result["models"] = [{"name": m["name"], "methods": m.get("supportedGenerationMethods", [])} for m in body["models"]]
        else:
            result["body"] = body
        print(json.dumps(result, ensure_ascii=False).replace(key, "[REDACTED]"), flush=True)
        return body

    listing = probe("list_v1beta", "v1beta/models?pageSize=100")
    probe("list_v1", "v1/models?pageSize=100")
    content = {"contents": [{"role": "user", "parts": [{"text": "Reply only with OK."}]}]}
    probe("count_current_model", "v1beta/models/gemini-3.8-flash:countTokens", content)
    probe("generate_current_model", "v1beta/models/gemini-3.8-flash:generateContent", content)
    available = [m["name"] for m in listing.get("models", []) if "generateContent" in m.get("supportedGenerationMethods", [])]
    alternative = next((m for m in ["models/gemini-2.5-flash", "models/gemini-2.0-flash"] if m in available), None)
    if alternative is None:
        alternative = next((m for m in available if "flash" in m and m != "models/gemini-3.8-flash"), None)
    if alternative:
        probe("generate_alternative:" + alternative, "v1beta/" + alternative + ":generateContent", content)


if __name__ == "__main__":
    main()
