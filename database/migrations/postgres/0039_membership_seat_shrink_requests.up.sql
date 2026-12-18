-- sdkwork:migration
-- id: 0039_membership_seat_shrink_requests
-- engine: postgres
-- module: sdkwork-order
-- purpose: Persist dedicated paid-team seat-shrink requests, frozen partial
--   refund quotes, and refund obligations separate from full purchase refunds.
-- reversible: true
-- rollback: down-migration - already committed membership shrinks and paid
--   refunds remain external evidence and are not reversed.
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: none.

BEGIN;

CREATE TABLE IF NOT EXISTS commerce_membership_seat_shrink_request (
    id                         TEXT NOT NULL,
    tenant_id                  TEXT NOT NULL,
    organization_id            TEXT NOT NULL DEFAULT '0',
    owner_user_id              TEXT NOT NULL,
    subscription_id            TEXT NOT NULL,
    expected_version           BIGINT NOT NULL,
    target_seats               INTEGER NOT NULL,
    idempotency_key            TEXT NOT NULL,
    request_fingerprint        TEXT NOT NULL,
    requested_at               TIMESTAMPTZ NOT NULL,
    status                     TEXT NOT NULL,
    membership_shrink_id       TEXT,
    membership_receipt_json    JSONB,
    previous_seats             INTEGER,
    occupied_seats             INTEGER,
    floor_seats                INTEGER,
    subscription_version_after BIGINT,
    last_error                 TEXT,
    created_at                 TIMESTAMPTZ NOT NULL,
    updated_at                 TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_shrink_request PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_shrink_idempotency
        UNIQUE (tenant_id, organization_id, owner_user_id, idempotency_key),
    CONSTRAINT ck_commerce_membership_seat_shrink_target CHECK (target_seats >= 1),
    CONSTRAINT ck_commerce_membership_seat_shrink_version CHECK (expected_version >= 0),
    CONSTRAINT ck_commerce_membership_seat_shrink_status CHECK (status IN (
        'quoted', 'membership_failed', 'membership_committing', 'membership_committed',
        'no_refund', 'refund_obligation_pending', 'refunded', 'no_op'
    ))
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_shrink_subscription
    ON commerce_membership_seat_shrink_request (
        tenant_id, organization_id, subscription_id, requested_at DESC
    );

CREATE TABLE IF NOT EXISTS commerce_membership_seat_refund_quote (
    request_id                TEXT NOT NULL,
    tenant_id                 TEXT NOT NULL,
    organization_id           TEXT NOT NULL DEFAULT '0',
    owner_user_id             TEXT NOT NULL,
    source_order_id           TEXT NOT NULL,
    currency_code             VARCHAR(3) NOT NULL,
    paid_amount_minor         BIGINT NOT NULL,
    prior_refunds_minor       BIGINT NOT NULL,
    refundable_before_minor   BIGINT NOT NULL,
    previous_seats            INTEGER NOT NULL,
    target_seats              INTEGER NOT NULL,
    removed_seats             INTEGER NOT NULL,
    period_starts_at          TIMESTAMPTZ NOT NULL,
    period_ends_at            TIMESTAMPTZ NOT NULL,
    period_micros             BIGINT NOT NULL,
    remaining_micros          BIGINT NOT NULL,
    policy_version            TEXT NOT NULL,
    quoted_refund_minor       BIGINT NOT NULL,
    created_at                TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_refund_quote PRIMARY KEY (request_id),
    CONSTRAINT fk_commerce_membership_seat_refund_quote_request
        FOREIGN KEY (request_id) REFERENCES commerce_membership_seat_shrink_request(id)
        ON DELETE RESTRICT,
    CONSTRAINT ck_commerce_membership_seat_refund_quote_amounts CHECK (
        paid_amount_minor >= 0 AND prior_refunds_minor >= 0
        AND refundable_before_minor >= 0
        AND refundable_before_minor = paid_amount_minor - prior_refunds_minor
        AND removed_seats > 0
        AND quoted_refund_minor >= 0
        AND quoted_refund_minor <= refundable_before_minor
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_window CHECK (
        period_starts_at < period_ends_at
        AND period_micros > 0
        AND remaining_micros > 0
        AND remaining_micros <= period_micros
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_currency CHECK (
        currency_code ~ '^[A-Z]{3}$'
    )
);

CREATE TABLE IF NOT EXISTS commerce_membership_seat_refund_obligation (
    id                    TEXT NOT NULL,
    tenant_id             TEXT NOT NULL,
    organization_id       TEXT NOT NULL DEFAULT '0',
    owner_user_id         TEXT NOT NULL,
    request_id            TEXT NOT NULL,
    source_order_id       TEXT NOT NULL,
    amount_minor          BIGINT NOT NULL,
    currency_code         VARCHAR(3) NOT NULL,
    purpose               TEXT NOT NULL DEFAULT 'membership_seat_shrink',
    status                TEXT NOT NULL,
    psp_request_id        TEXT,
    psp_refund_reference  TEXT,
    idempotency_key       TEXT NOT NULL,
    attempts              INTEGER NOT NULL DEFAULT 0,
    last_error            TEXT,
    created_at            TIMESTAMPTZ NOT NULL,
    updated_at            TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_refund_obligation PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_refund_obligation_request
        UNIQUE (tenant_id, request_id),
    CONSTRAINT uk_commerce_membership_seat_refund_obligation_idem
        UNIQUE (tenant_id, idempotency_key),
    CONSTRAINT ck_commerce_membership_seat_refund_obligation_purpose
        CHECK (purpose = 'membership_seat_shrink'),
    CONSTRAINT ck_commerce_membership_seat_refund_obligation_status
        CHECK (status IN ('pending_psp_unwired', 'submitted', 'completed', 'failed')),
    CONSTRAINT ck_commerce_membership_seat_refund_obligation_amount CHECK (amount_minor > 0),
    CONSTRAINT fk_commerce_membership_seat_refund_obligation_request
        FOREIGN KEY (request_id) REFERENCES commerce_membership_seat_shrink_request(id)
        ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_obligation_order
    ON commerce_membership_seat_refund_obligation (
        tenant_id, source_order_id, status
    );

COMMIT;
