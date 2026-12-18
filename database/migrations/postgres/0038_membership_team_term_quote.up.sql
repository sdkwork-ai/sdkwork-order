-- sdkwork:migration
-- id: 0038_membership_team_term_quote
-- engine: postgres
-- module: sdkwork-order
-- purpose: Persist the server request time and an immutable quote for a
--   remaining-period, seat-prorated team expansion.
-- reversible: true
-- rollback: down-migration
-- transactional: true
-- lock: lightweight
-- lock_timeout: 2s
-- statement_timeout: 30s
-- backfill: existing membership orders received requested_at from the exact
--   created_at value written by the current order-creation path.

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

COMMIT;
