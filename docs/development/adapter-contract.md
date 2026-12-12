# Engine adapter contract

The adapter contract normalizes transport and lifecycle, not database semantics.

## Required operations

Each adapter owns:

- Parse/validate structured profiles and resolve native connection options.
- Connect and return server identity, transport state, principal where safe, and negotiated capabilities.
- Lazily discover namespaces and objects.
- Describe an object with native metadata and definition provenance.
- Execute one typed native request as an event stream.
- Cancel one exact operation and report confirmed/unknown outcome.
- Begin, commit, roll back, and report transaction state where supported.
- Stream an immutable export specification without materializing all data.
- Map native errors into a stable, redacted taxonomy while retaining safe native codes.

## Invariants

- Profiles are structured; pasted URIs are parsed and secrets separated.
- Capabilities come from adapter/version/topology evidence, not UI guesses.
- Each execution has an ID and generation; cancellation cannot target another operation.
- Generated scalar values use native driver binding.
- Generated identifiers use one dialect-specific quote/compiler path and metadata allow-list.
- Raw user queries are never silently translated or rewritten.
- Connection/transaction state marked unknown is not reused until proven safe.
- No automatic retry of writes, commit, DDL, or ambiguous disconnects.

## Lossless values

The IPC protocol uses tagged values. Integers, unsigned values, arbitrary decimals, NaN/infinities, binary, UUID, JSON, temporal values, and BSON cannot be coerced to ordinary JavaScript numbers/objects when that loses information. Large cells have byte limits and an explicit value-inspection path.

MongoDB uses canonical Extended JSON for a lossless textual boundary. SQL JSON is preserved as raw validated text plus native type metadata.

## Events

An execution stream may emit:

- accepted/started with context and safety classification;
- result-set metadata;
- bounded row/document batch;
- affected-row count;
- server notice/warning;
- transaction-state change;
- preview-limit/truncation notice;
- cancel-requested acknowledgement;
- completed, failed, canceled, or unknown terminal state.

Every event is redacted, size-limited, tied to the operation generation, and safe to ignore after the operation becomes stale.

## Error taxonomy

Stable categories include authentication, authorization, network, TLS, not-found, syntax, constraint, conflict, lock-timeout, query-timeout, canceled, busy, transaction-aborted, connection-lost, unsupported, resource, validation, and unknown. Mapping uses native codes/SQLSTATE/error labels, not fragile message matching.

The SQLite adapter derives guidance, labels and retry policy from structured result codes. It discards driver text, including SQL input, file paths and trigger messages. Errors raised by the driver without a SQLite code use fixed guidance. The shared text redactor also masks common credential assignments and URI user information. Adapters must keep raw driver diagnostics out of error fields even when a credential pattern would be recognized.

## Contract fixtures

Every declared capability must pass common real-engine fixtures for TLS, permission visibility, Unicode/quoted identifiers, type fidelity, paging, query errors, cancel/timeout, transaction recovery, export, redaction, and resource bounds. An adapter may explicitly return unsupported; it may not imitate success.

