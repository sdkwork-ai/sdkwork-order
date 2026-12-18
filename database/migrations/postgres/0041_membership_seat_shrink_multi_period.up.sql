-- sdkwork:migration
-- id: 0041_membership_seat_shrink_multi_period
-- engine: postgres
-- module: sdkwork-order
-- purpose: Extend the dedicated team seat-shrink refund from one paid order to
--   every paid coverage period (purchase, renewal, add_seats) with frozen
--   per-order allocations, per-line obligations and per-line refund requests.
-- reversible: true
-- rollback: down-migration
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: one line per existing frozen single-order quote so in-flight
--   obligations keep resolving through the same frozen amount.

BEGIN;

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

COMMIT;
