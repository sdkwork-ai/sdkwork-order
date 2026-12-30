-- sdkwork:migration
-- id: 0053_order_baseline_reconcile
-- engine: postgres
-- module: order
-- purpose: Reconcile membership seat quote/shrink/refund tables, indexes, owner-aware foreign keys, and money constraints skipped by the baseline.
-- reversible: false
-- rollback: forward-fix (reconciles schema objects skipped by baseline coverage; removing them would restore the drifted schema)
-- transactional: true
-- lock: table
-- lock_timeout: 5s
-- statement_timeout: 60s

BEGIN;

ALTER TABLE commerce_order
    ADD COLUMN IF NOT EXISTS requested_at TIMESTAMPTZ;
ALTER TABLE commerce_order
    ADD COLUMN IF NOT EXISTS requested_at_provenance TEXT;

UPDATE commerce_order
SET requested_at = created_at,
    requested_at_provenance = 'legacy_created_at'
WHERE subject = 'membership'
  AND requested_at IS NULL
  AND created_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS commerce_membership_seat_quote (
    id                         TEXT NOT NULL,
    tenant_id                  TEXT NOT NULL,
    organization_id            TEXT NOT NULL DEFAULT '0',
    owner_user_id              TEXT NOT NULL,
    order_id                   TEXT NOT NULL,
    order_item_id              TEXT NOT NULL,
    subscription_id            TEXT NOT NULL,
    period_id                  TEXT NOT NULL,
    subscription_version       BIGINT NOT NULL,
    term_version               BIGINT NOT NULL,
    period_starts_at           TIMESTAMPTZ NOT NULL,
    period_ends_at             TIMESTAMPTZ NOT NULL,
    requested_at               TIMESTAMPTZ NOT NULL,
    term_unit_price_minor      BIGINT NOT NULL,
    currency_code              VARCHAR(3) NOT NULL,
    added_seats                BIGINT NOT NULL,
    total_time_micros          BIGINT NOT NULL,
    remaining_time_micros      BIGINT NOT NULL,
    formula_version            TEXT NOT NULL,
    quoted_amount_minor        BIGINT NOT NULL,
    valid_until                TIMESTAMPTZ NOT NULL,
    created_at                 TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_quote PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_quote_order UNIQUE (tenant_id, order_id),
    CONSTRAINT uk_commerce_membership_seat_quote_item UNIQUE (tenant_id, order_item_id),
    CONSTRAINT ck_commerce_membership_seat_quote_amounts CHECK (
        term_unit_price_minor >= 0
        AND added_seats >= 1
        AND total_time_micros > 0
        AND remaining_time_micros > 0
        AND remaining_time_micros <= total_time_micros
        AND quoted_amount_minor >= 0
    ),
    CONSTRAINT ck_commerce_membership_seat_quote_window CHECK (
        period_starts_at < period_ends_at
        AND requested_at >= period_starts_at
        AND valid_until <= period_ends_at
        AND valid_until > requested_at
    ),
    CONSTRAINT ck_commerce_membership_seat_quote_currency CHECK (
        currency_code ~ '^[A-Z]{3}$'
    )
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_quote_subscription
    ON commerce_membership_seat_quote (
        tenant_id, organization_id, subscription_id, requested_at DESC
    );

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

ALTER TABLE commerce_membership_seat_refund_quote
    ADD COLUMN IF NOT EXISTS payment_attempt_id TEXT,
    ADD COLUMN IF NOT EXISTS payment_method TEXT,
    ADD COLUMN IF NOT EXISTS provider_code TEXT,
    ADD COLUMN IF NOT EXISTS captured_amount_minor BIGINT,
    ADD COLUMN IF NOT EXISTS captured_currency_code VARCHAR(3);

ALTER TABLE commerce_membership_seat_refund_obligation
    ADD COLUMN IF NOT EXISTS payment_attempt_id TEXT,
    ADD COLUMN IF NOT EXISTS payment_method TEXT,
    ADD COLUMN IF NOT EXISTS provider_code TEXT,
    ADD COLUMN IF NOT EXISTS captured_amount_minor BIGINT,
    ADD COLUMN IF NOT EXISTS captured_currency_code VARCHAR(3),
    ADD COLUMN IF NOT EXISTS psp_idempotency_key TEXT;

ALTER TABLE commerce_order_refund_request
    ADD COLUMN IF NOT EXISTS purpose TEXT NOT NULL DEFAULT 'order_refund',
    ADD COLUMN IF NOT EXISTS membership_seat_shrink_request_id TEXT,
    ADD COLUMN IF NOT EXISTS membership_seat_refund_obligation_id TEXT;

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_status;
UPDATE commerce_membership_seat_refund_obligation
   SET status = 'pending_psp'
 WHERE status = 'pending_psp_unwired';
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT ck_commerce_membership_seat_refund_obligation_status
    CHECK (status IN ('pending_psp', 'submitted', 'completed', 'failed'));

ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_purpose;
ALTER TABLE commerce_order_refund_request
    ADD CONSTRAINT ck_commerce_order_refund_request_purpose
    CHECK (purpose IN ('order_refund', 'membership_seat_shrink'));
ALTER TABLE commerce_order_refund_request
    DROP CONSTRAINT IF EXISTS ck_commerce_order_refund_request_seat_shrink_link;
ALTER TABLE commerce_order_refund_request
    ADD CONSTRAINT ck_commerce_order_refund_request_seat_shrink_link
    CHECK (
        (purpose = 'order_refund'
         AND membership_seat_shrink_request_id IS NULL
         AND membership_seat_refund_obligation_id IS NULL)
        OR
        (purpose = 'membership_seat_shrink'
         AND membership_seat_shrink_request_id IS NOT NULL
         AND membership_seat_refund_obligation_id IS NOT NULL)
    );

CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_request
    ON commerce_order_refund_request (tenant_id, membership_seat_shrink_request_id)
    WHERE membership_seat_shrink_request_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS uk_order_refund_request_seat_shrink_obligation
    ON commerce_order_refund_request (tenant_id, membership_seat_refund_obligation_id)
    WHERE membership_seat_refund_obligation_id IS NOT NULL;

ALTER TABLE commerce_membership_seat_refund_quote
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_quote_payment_snapshot;
ALTER TABLE commerce_membership_seat_refund_quote
    ADD CONSTRAINT ck_commerce_membership_seat_refund_quote_payment_snapshot
    CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor = paid_amount_minor
         AND captured_currency_code = currency_code)
    );

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS ck_commerce_membership_seat_refund_obligation_payment_snapshot;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT ck_commerce_membership_seat_refund_obligation_payment_snapshot
    CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL
         AND psp_idempotency_key IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor >= amount_minor
         AND captured_currency_code = currency_code
         AND psp_idempotency_key IS NOT NULL)
    );

CREATE TABLE IF NOT EXISTS commerce_membership_seat_refund_quote_line (
    id                       TEXT NOT NULL,
    request_id               TEXT NOT NULL,
    line_no                  INTEGER NOT NULL,
    tenant_id                TEXT NOT NULL,
    organization_id          TEXT NOT NULL DEFAULT '0',
    owner_user_id            TEXT NOT NULL,
    period_id                TEXT NOT NULL,
    period_kind              TEXT NOT NULL,
    period_starts_at         TIMESTAMPTZ NOT NULL,
    period_ends_at           TIMESTAMPTZ NOT NULL,
    source_order_id          TEXT NOT NULL,
    source_order_item_id     TEXT,
    source_action            TEXT NOT NULL,
    seats_basis              BIGINT NOT NULL,
    paid_amount_minor        BIGINT NOT NULL,
    prior_refunds_minor      BIGINT NOT NULL,
    refundable_before_minor  BIGINT NOT NULL,
    removed_seats_applied    BIGINT NOT NULL,
    coverage_starts_at       TIMESTAMPTZ NOT NULL,
    coverage_ends_at         TIMESTAMPTZ NOT NULL,
    coverage_micros          BIGINT NOT NULL,
    remaining_micros         BIGINT NOT NULL,
    currency_code            VARCHAR(3) NOT NULL,
    payment_attempt_id       TEXT,
    payment_method           TEXT,
    provider_code            TEXT,
    captured_amount_minor    BIGINT,
    captured_currency_code   VARCHAR(3),
    quoted_refund_minor      BIGINT NOT NULL,
    policy_version           TEXT NOT NULL,
    created_at               TIMESTAMPTZ NOT NULL,
    CONSTRAINT pk_commerce_membership_seat_refund_quote_line PRIMARY KEY (id),
    CONSTRAINT uk_commerce_membership_seat_refund_quote_line_no
        UNIQUE (tenant_id, request_id, line_no),
    CONSTRAINT uk_commerce_membership_seat_refund_quote_line_order
        UNIQUE (tenant_id, request_id, source_order_id),
    CONSTRAINT fk_commerce_membership_seat_refund_quote_line_request
        FOREIGN KEY (request_id)
        REFERENCES commerce_membership_seat_shrink_request(id)
        ON DELETE RESTRICT,
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_period_kind
        CHECK (period_kind IN ('current', 'future')),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_action
        CHECK (source_action IN ('purchase', 'renew', 'add_seats')),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_amounts CHECK (
        line_no >= 0
        AND seats_basis > 0
        AND paid_amount_minor > 0
        AND prior_refunds_minor >= 0
        AND refundable_before_minor >= 0
        AND refundable_before_minor = paid_amount_minor - prior_refunds_minor
        AND removed_seats_applied >= 0
        AND removed_seats_applied <= seats_basis
        AND quoted_refund_minor >= 0
        AND quoted_refund_minor <= refundable_before_minor
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_window CHECK (
        period_starts_at < period_ends_at
        AND coverage_starts_at >= period_starts_at
        AND coverage_ends_at <= period_ends_at
        AND coverage_starts_at < coverage_ends_at
        AND coverage_micros > 0
        AND remaining_micros > 0
        AND remaining_micros <= coverage_micros
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_currency CHECK (
        currency_code ~ '^[A-Z]{3}$'
        AND (captured_currency_code IS NULL OR captured_currency_code ~ '^[A-Z]{3}$')
    ),
    CONSTRAINT ck_commerce_membership_seat_refund_quote_line_payment_snapshot CHECK (
        (payment_attempt_id IS NULL
         AND payment_method IS NULL
         AND provider_code IS NULL
         AND captured_amount_minor IS NULL
         AND captured_currency_code IS NULL)
        OR
        (payment_attempt_id IS NOT NULL
         AND payment_method IS NOT NULL
         AND provider_code IS NOT NULL
         AND captured_amount_minor = paid_amount_minor
         AND captured_currency_code = currency_code)
    )
);

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_line_period
    ON commerce_membership_seat_refund_quote_line (
        tenant_id, request_id, period_starts_at, line_no
    );
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_line_order
    ON commerce_membership_seat_refund_quote_line (
        tenant_id, source_order_id, created_at DESC
    );

-- Backfill one frozen line for every pre-existing single-order quote. The
-- original quote remains the summary row; the line is the operational unit.
INSERT INTO commerce_membership_seat_refund_quote_line
    (id, request_id, line_no, tenant_id, organization_id, owner_user_id,
     period_id, period_kind, period_starts_at, period_ends_at, source_order_id,
     source_action, seats_basis, paid_amount_minor, prior_refunds_minor,
     refundable_before_minor, removed_seats_applied, coverage_starts_at,
     coverage_ends_at, coverage_micros, remaining_micros, currency_code,
     payment_attempt_id, payment_method, provider_code, captured_amount_minor,
     captured_currency_code, quoted_refund_minor, policy_version, created_at)
SELECT
    'membership-seat-refund-line-' || q.request_id || '-0',
    q.request_id,
    0,
    q.tenant_id,
    q.organization_id,
    q.owner_user_id,
    '',
    'current',
    q.period_starts_at,
    q.period_ends_at,
    q.source_order_id,
    'purchase',
    q.previous_seats,
    q.paid_amount_minor,
    q.prior_refunds_minor,
    q.refundable_before_minor,
    q.removed_seats,
    q.period_starts_at,
    q.period_ends_at,
    q.period_micros,
    q.remaining_micros,
    q.currency_code,
    q.payment_attempt_id,
    q.payment_method,
    q.provider_code,
    q.captured_amount_minor,
    q.captured_currency_code,
    q.quoted_refund_minor,
    q.policy_version,
    q.created_at
FROM commerce_membership_seat_refund_quote q
JOIN commerce_membership_seat_shrink_request r
  ON r.tenant_id = q.tenant_id AND r.id = q.request_id
WHERE NOT EXISTS (
    SELECT 1
    FROM commerce_membership_seat_refund_quote_line l
    WHERE l.tenant_id = q.tenant_id AND l.request_id = q.request_id
)
ON CONFLICT (tenant_id, request_id, line_no) DO NOTHING;

ALTER TABLE commerce_membership_seat_refund_obligation
    ADD COLUMN IF NOT EXISTS quote_line_id TEXT,
    ADD COLUMN IF NOT EXISTS period_id TEXT;

UPDATE commerce_membership_seat_refund_obligation o
SET quote_line_id = l.id,
    period_id = l.period_id
FROM commerce_membership_seat_refund_quote_line l
WHERE l.tenant_id = o.tenant_id
  AND l.request_id = o.request_id
  AND l.line_no = 0
  AND (o.quote_line_id IS NULL OR o.period_id IS NULL);

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS uk_commerce_membership_seat_refund_obligation_request;

CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_obligation_line
    ON commerce_membership_seat_refund_obligation (tenant_id, quote_line_id)
    WHERE quote_line_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_obligation_period
    ON commerce_membership_seat_refund_obligation (tenant_id, request_id, period_id);

ALTER TABLE commerce_membership_seat_refund_obligation
    DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_quote_line;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_quote_line
    FOREIGN KEY (quote_line_id)
    REFERENCES commerce_membership_seat_refund_quote_line (id)
    ON DELETE RESTRICT;

-- One dedicated refund request now exists per frozen order line. Uniqueness is
-- by obligation link; the old request-wide unique index would cap a shrink at
-- one order and is replaced.
DROP INDEX IF EXISTS uk_order_refund_request_seat_shrink_request;

CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_tenant_scope
    ON commerce_membership_seat_refund_quote (tenant_id);
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_obligation_request_id
    ON commerce_membership_seat_refund_obligation (request_id);
CREATE INDEX IF NOT EXISTS idx_commerce_membership_seat_refund_quote_line_request_id
    ON commerce_membership_seat_refund_quote_line (request_id);
DROP INDEX IF EXISTS uk_commerce_membership_seat_refund_obligation_line;
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_obligation_line
    ON commerce_membership_seat_refund_obligation (tenant_id, organization_id, quote_line_id)
    WHERE quote_line_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_cart_scope_id
    ON commerce_cart (tenant_id, organization_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_shrink_request_scope_id
    ON commerce_membership_seat_shrink_request (tenant_id, organization_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS uk_commerce_membership_seat_refund_quote_line_scope_id
    ON commerce_membership_seat_refund_quote_line (tenant_id, organization_id, id);

ALTER TABLE commerce_cart_item DROP CONSTRAINT IF EXISTS fk_commerce_cart_item_cart;
ALTER TABLE commerce_cart_item
    ADD CONSTRAINT fk_commerce_cart_item_cart
    FOREIGN KEY (tenant_id, organization_id, cart_id)
    REFERENCES commerce_cart (tenant_id, organization_id, id) ON DELETE CASCADE;

ALTER TABLE commerce_membership_seat_refund_quote DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_quote_request;
ALTER TABLE commerce_membership_seat_refund_quote
    ADD CONSTRAINT fk_commerce_membership_seat_refund_quote_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_quote_line DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_quote_line_request;
ALTER TABLE commerce_membership_seat_refund_quote_line
    ADD CONSTRAINT fk_commerce_membership_seat_refund_quote_line_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_obligation DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_request;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_request
    FOREIGN KEY (tenant_id, organization_id, request_id)
    REFERENCES commerce_membership_seat_shrink_request (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

ALTER TABLE commerce_membership_seat_refund_obligation DROP CONSTRAINT IF EXISTS fk_commerce_membership_seat_refund_obligation_quote_line;
ALTER TABLE commerce_membership_seat_refund_obligation
    ADD CONSTRAINT fk_commerce_membership_seat_refund_obligation_quote_line
    FOREIGN KEY (tenant_id, organization_id, quote_line_id)
    REFERENCES commerce_membership_seat_refund_quote_line (tenant_id, organization_id, id)
    ON DELETE RESTRICT;

DO $con$
BEGIN
    ALTER TABLE commerce_order_withdrawal_request
        ADD CONSTRAINT ck_commerce_order_withdrawal_request_provider_amount_non_negative
        CHECK (provider_amount >= 0);
EXCEPTION
    WHEN duplicate_object THEN NULL;
    WHEN undefined_table THEN NULL;
END $con$;
DO $con$
BEGIN
    ALTER TABLE commerce_after_sales_request_item
        ADD CONSTRAINT ck_commerce_after_sales_request_item_requested_amount_non_negative
        CHECK (requested_amount >= 0);
EXCEPTION
    WHEN duplicate_object THEN NULL;
    WHEN undefined_table THEN NULL;
END $con$;

COMMIT;
