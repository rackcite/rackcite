#!/usr/bin/env python3
"""Measure OpenAI-compatible inference-provider accuracy on data/labels.json.

Runs both independent prompts (extractor + exception transcriber) per labelled
case with temperature 0 and max_tokens 600, scores predictions exactly like
src/inference.rs::score_predictions, and writes data/model-accuracy.json.

Stdlib only. Never prints the API key. Refuses to run (non-dry-run) without
INFERENCE_API_KEY. Use --dry-run to print the plan without network calls.
"""

from __future__ import annotations

import argparse
import datetime
import json
import math
import os
import sys
import urllib.request
from pathlib import Path
from typing import Any, Dict, List

DEFAULT_BASE_URL = "https://api.hub.sybil.com/v1"
DEFAULT_MODEL = "deepseek-ai/DeepSeek-V4.1-Flash-1214"
DEFAULT_PROVIDER = "sybil"
PRICE_TOLERANCE = 0.005
EXTRACTOR_FIELDS = [
    "provider",
    "gpu",
    "variant",
    "pricePerHourUsd",
    "unit",
    "billing",
    "sourceSpan",
]

FORTYTWO_SYSTEM_PROMPT = 'Extract a single GPU pricing record from the user pricing text. Reply with JSON only, no prose: {"provider": string, "gpu": string, "variant": string, "pricePerHourUsd": number, "unit": string, "billing": string, "sourceSpan": string}. Rules: provider is every word before the GPU name exactly as written (for example a two-word provider stays two words). variant is the word right after the GPU name. billing is the word(s) between variant and the price. unit is the exact unit phrase after the price including the word per (for example per GPU-hour). sourceSpan is exactly the dollar price plus the unit phrase and nothing else (for example $4.39 per GPU-hour), an exact verbatim substring. Never invent values.'

ZAI_SYSTEM_PROMPT = 'List the caveat or exception phrases in the user pricing text. Reply with JSON only, no prose: {"exceptions": [string]}. Caveats appear after a semicolon, separated by commas: return each comma-separated phrase trimmed, exactly as written, one array item per phrase. If there is no semicolon caveat section, return an empty array.'

REPO_ROOT = Path(__file__).resolve().parent.parent
LABELS_PATH = REPO_ROOT / "data" / "labels.json"
OUTPUT_PATH = REPO_ROOT / "data" / "model-accuracy.json"


def rounded_ratio(num: int, den: int) -> float:
    if den == 0:
        return 0.0
    value = num / den
    return math.floor(value * 10000.0 + 0.5) / 10000.0


def _is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def field_matches(field: str, pred: Dict[str, Any], label: Dict[str, Any]) -> bool:
    if field == "pricePerHourUsd":
        value = pred.get(field)
        expected = label.get(field)
        if not _is_number(value) or not _is_number(expected):
            return False
        value_f = float(value)
        return math.isfinite(value_f) and abs(value_f - float(expected)) <= PRICE_TOLERANCE
    return pred.get(field) == label.get(field)


def score_predictions(predictions: List[Dict[str, Any]], cases: List[Dict[str, Any]]) -> Dict[str, Any]:
    case_count = len(cases)
    field_hits = {field: 0 for field in EXTRACTOR_FIELDS}
    case_exact_hits = 0
    exception_tp = 0
    pred_exception_total = 0
    label_exception_total = 0

    for index, case in enumerate(cases):
        pred = predictions[index] if index < len(predictions) and isinstance(predictions[index], dict) else {}
        label = case.get("label", {})
        case_exact = True
        for field in EXTRACTOR_FIELDS:
            if field_matches(field, pred, label):
                field_hits[field] += 1
            else:
                case_exact = False
        if case_exact:
            case_exact_hits += 1

        pred_exceptions = pred.get("exceptions")
        pred_set = {
            item for item in pred_exceptions if isinstance(item, str)
        } if isinstance(pred_exceptions, list) else set()
        label_exceptions = label.get("exceptions") or []
        label_set = {
            item for item in label_exceptions if isinstance(item, str)
        }
        exception_tp += len(pred_set & label_set)
        pred_exception_total += len(pred_set)
        label_exception_total += len(label_set)

    per_field = {
        field: rounded_ratio(field_hits[field], case_count)
        for field in EXTRACTOR_FIELDS
    }
    total_hits = sum(field_hits.values())
    precision = rounded_ratio(exception_tp, pred_exception_total)
    recall = rounded_ratio(exception_tp, label_exception_total)
    if precision + recall == 0.0:
        f1 = 0.0
    else:
        f1 = math.floor((2.0 * precision * recall / (precision + recall)) * 10000.0 + 0.5) / 10000.0

    return {
        "caseCount": case_count,
        "perField": per_field,
        "overallFieldAccuracy": rounded_ratio(total_hits, case_count * len(EXTRACTOR_FIELDS)),
        "caseExactMatchRate": rounded_ratio(case_exact_hits, case_count),
        "exceptions": {"precision": precision, "recall": recall, "f1": f1},
    }


def call_chat(
    base_url: str,
    api_key: str,
    model: str,
    system_prompt: str,
    source_text: str,
) -> Dict[str, Any]:
    url = base_url.rstrip("/") + "/chat/completions"
    request_body = {
        "model": model,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": source_text},
        ],
        "temperature": 0.0,
        "max_tokens": 600,
        "stream": False,
    }
    request = urllib.request.Request(
        url,
        data=json.dumps(request_body).encode("utf-8"),
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
        method="POST",
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        payload = json.loads(response.read().decode("utf-8"))
    return payload


def parse_content(payload: Dict[str, Any]) -> Any:
    try:
        content = payload["choices"][0]["message"]["content"].strip()
        return json.loads(content)
    except (KeyError, IndexError, TypeError, AttributeError, ValueError):
        return None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="print the measurement plan (cases/calls) without network calls",
    )
    args = parser.parse_args()

    api_key = os.environ.get("INFERENCE_API_KEY", "").strip()
    base_url = os.environ.get("INFERENCE_BASE_URL", "").strip() or DEFAULT_BASE_URL
    model = os.environ.get("INFERENCE_MODEL", "").strip() or DEFAULT_MODEL
    provider = os.environ.get("INFERENCE_PROVIDER", "").strip() or DEFAULT_PROVIDER

    labels = json.loads(LABELS_PATH.read_text(encoding="utf-8"))
    cases = labels.get("cases", [])

    if args.dry_run:
        print(
            f"dry-run: cases={len(cases)} calls={len(cases) * 2} "
            f"provider={provider} model={model} base_url={base_url}"
        )
        print(f"dry-run: api key {'configured' if api_key else 'missing (measurement would refuse)'}")
        print(f"dry-run: would write {OUTPUT_PATH.relative_to(REPO_ROOT)}")
        return 0

    if not api_key:
        print(
            "error: INFERENCE_API_KEY is not set; refusing to run without a key",
            file=sys.stderr,
        )
        return 1

    predictions: List[Dict[str, Any]] = []
    prompt_tokens = 0
    completion_tokens = 0
    calls = 0

    for case in cases:
        source_text = case["sourceText"]
        extract_payload = call_chat(
            base_url, api_key, model, FORTYTWO_SYSTEM_PROMPT, source_text
        )
        calls += 1
        exception_payload = call_chat(
            base_url, api_key, model, ZAI_SYSTEM_PROMPT, source_text
        )
        calls += 1

        for payload in (extract_payload, exception_payload):
            usage = payload.get("usage") if isinstance(payload, dict) else None
            if isinstance(usage, dict):
                prompt_tokens += int(usage.get("prompt_tokens") or 0)
                completion_tokens += int(usage.get("completion_tokens") or 0)

        extracted = parse_content(extract_payload)
        prediction: Dict[str, Any] = dict(extracted) if isinstance(extracted, dict) else {}
        exception_content = parse_content(exception_payload)
        exceptions = (
            exception_content.get("exceptions")
            if isinstance(exception_content, dict)
            else []
        )
        prediction["exceptions"] = exceptions if isinstance(exceptions, list) else []
        predictions.append(prediction)

    metrics = score_predictions(predictions, cases)
    output = {
        "status": "measured",
        "provider": provider,
        "model": model,
        "measuredAtUtc": datetime.datetime.now(datetime.timezone.utc).strftime(
            "%Y-%m-%dT%H:%M:%SZ"
        ),
        "dataset": labels.get("name", "rackcite-labels"),
        "caseCount": len(cases),
        "metrics": metrics,
        "usage": {
            "promptTokens": prompt_tokens,
            "completionTokens": completion_tokens,
            "calls": calls,
        },
    }
    OUTPUT_PATH.write_text(json.dumps(output, indent=2) + "\n", encoding="utf-8")
    print(
        f"measured: cases={len(cases)} calls={calls} "
        f"overallFieldAccuracy={metrics['overallFieldAccuracy']} "
        f"wrote {OUTPUT_PATH.relative_to(REPO_ROOT)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
