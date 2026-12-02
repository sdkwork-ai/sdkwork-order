import type { ReactNode } from "react";
import { RotateCcw, Search } from "lucide-react";
import {
  Button,
  StatusBadge,
  type StatusBadgeVariant,
} from "@sdkwork/ui-pc-react";
import { AdminFilterPanel, AdminListPagination } from "@sdkwork/order-pc-admin-orders";
import { useTradeAdminI18n } from "../i18n/intl";

export function formatTimestamp(value?: string, locale?: string): string {
  if (!value) return "--";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString(locale ?? "zh-CN");
}

/**
 * Formats a decimal amount string with thousands separators and two fraction
 * digits, optionally appending the currency code. Invalid values are returned
 * as-is so backend decimals never corrupt the display.
 */
export function formatAmount(value?: string, locale?: string, currencyCode?: string): string {
  if (!value) return "-";
  const numeric = Number(value);
  if (!Number.isFinite(numeric)) return value;
  const formatted = numeric.toLocaleString(locale ?? "zh-CN", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });
  return currencyCode ? `${formatted} ${currencyCode}` : formatted;
}

/** Serializes the current page of a list into a UTF-8 CSV file for download. */
export function exportTradeListCsv(
  filename: string,
  headers: string[],
  rows: (string | number | null | undefined)[][],
): void {
  const escapeCell = (cell: string | number | null | undefined): string => {
    const text = String(cell ?? "");
    return /[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text;
  };
  const lines = [headers, ...rows].map((row) => row.map(escapeCell).join(","));
  // UTF-8 BOM keeps Chinese headers readable in Excel.
  const blob = new Blob([`\uFEFF${lines.join("\r\n")}`], { type: "text/csv;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  anchor.click();
  URL.revokeObjectURL(url);
}

/** Builds a `yyyyMMdd`-suffixed CSV filename from a list title. */
export function tradeCsvFilename(title: string): string {
  const now = new Date();
  const date = [
    now.getFullYear(),
    String(now.getMonth() + 1).padStart(2, "0"),
    String(now.getDate()).padStart(2, "0"),
  ].join("");
  return `${title}-${date}.csv`;
}

/**
 * Reads a query parameter from the browser URL for workbench deep links,
 * keeping the package free of host router dependencies. Rendered without a
 * browser (tests, SSR) this safely returns an empty value.
 */
export function readTradeUrlFilter(key: string): string {
  if (typeof window === "undefined") return "";
  try {
    return new URLSearchParams(window.location.search).get(key) ?? "";
  } catch {
    return "";
  }
}

/** Reads the `status` query parameter for workbench pending deep links. */
export function readTradeUrlStatusFilter(): string {
  return readTradeUrlFilter("status");
}

export function resolveTradeStatusVariant(status: string): StatusBadgeVariant {
  const normalized = status.toLowerCase();
  if (["completed", "approved", "succeeded", "success", "delivered", "paid"].includes(normalized)) return "success";
  if (["submitted", "pending", "processing", "created", "shipped", "pending_payment", "refunding"].includes(normalized)) return "warning";
  if (["rejected", "failed", "cancelled", "canceled", "withdrawn", "expired", "refunded", "retired"].includes(normalized)) return "danger";
  return "default";
}

/**
 * Resolves a localized status label.
 *
 * Lookup order: domain-specific key (`admin.trade.<domain>.status.<status>`)
 * first, then the shared status keys (`admin.trade.status.<status>`), then the
 * caller-provided label, and finally the raw status value. Unknown statuses
 * stay visible as-is instead of collapsing to a generic translation.
 */
export function resolveTradeStatusLabel(
  status: string,
  t: (key: string, fallback?: string) => string,
  domain?: string,
): string {
  const normalized = String(status ?? "").toLowerCase();
  if (!normalized) return t("admin.trade.common.noValue", "-");
  if (domain) {
    const domainLabel = t(`admin.trade.${domain}.status.${normalized}`, "");
    if (domainLabel !== "") return domainLabel;
  }
  const sharedLabel = t(`admin.trade.status.${normalized}`, "");
  return sharedLabel !== "" ? sharedLabel : status;
}

export function TradeStatusBadge({ domain, status, label }: { domain?: string; status: string; label?: string }) {
  const { t } = useTradeAdminI18n();
  const resolved = resolveTradeStatusLabel(status, t, domain);
  return (
    <StatusBadge
      className="whitespace-nowrap"
      label={resolved !== status ? resolved : label ?? status}
      showIcon
      status={status}
      variant={resolveTradeStatusVariant(status)}
    />
  );
}

/**
 * Apply/reset controls for the trading center filter card.
 *
 * Rendered in the `FilterBar` header slot so the fields keep the full card
 * width and the buttons never sit alone on a trailing row.
 */
export function TradeFilterActions({
  loading,
  onReset,
}: {
  loading: boolean;
  onReset: () => void;
}) {
  const { t } = useTradeAdminI18n();
  return (
    <div className="flex items-center gap-2">
      <Button
        className="h-9 px-3"
        disabled={loading}
        type="button"
        variant="outline"
        onClick={onReset}
      >
        <RotateCcw aria-hidden="true" className="mr-2 h-4 w-4" />
        {t("admin.trade.list.reset", "Reset")}
      </Button>
      <Button className="h-9 px-3" disabled={loading} type="submit">
        <Search aria-hidden="true" className="mr-2 h-4 w-4" />
        {t("admin.trade.list.search", "Search")}
      </Button>
    </div>
  );
}

/**
 * Collapsible filter card for trading center lists.
 *
 * Keeps the primary controls in one row and reveals the secondary
 * conditions only when the operator asks for them, so the table keeps the
 * screen space that used to be spent on a permanent filter grid.
 */
export function TradeFilterPanel({
  advanced,
  advancedCount = 0,
  children,
  loading,
  onReset,
}: {
  advanced?: ReactNode;
  advancedCount?: number;
  children: ReactNode;
  loading: boolean;
  onReset: () => void;
}) {
  const { t } = useTradeAdminI18n();
  return (
    <AdminFilterPanel
      actions={<TradeFilterActions loading={loading} onReset={onReset} />}
      advanced={advanced}
      advancedCount={advancedCount}
      advancedLabel={t("admin.trade.filter.more", "More filters")}
      collapsedLabel={t("admin.trade.filter.less", "Fewer filters")}
    >
      {children}
    </AdminFilterPanel>
  );
}

export interface TradeListPaginationProps {
  loading: boolean;
  onJump: (page: number) => void;
  onPageSizeChange: (pageSize: number) => void;
  page: number;
  pageSize: number;
  pageSizeOptions?: number[];
  totalItems: number;
  totalPages: number;
}

/**
 * Trading center table footer pagination.
 *
 * Wraps the shared order admin pager so every trading list resolves its
 * copy through the trading center locale bundle. The layout is owned by
 * `AdminListPagination`: one unbroken control group, so the first/last
 * buttons can never wrap onto a second row.
 */
export function TradeListPagination({
  loading,
  onJump,
  onPageSizeChange,
  page,
  pageSize,
  pageSizeOptions,
  totalItems,
  totalPages,
}: TradeListPaginationProps) {
  const { t } = useTradeAdminI18n();
  return (
    <AdminListPagination
      labels={{
        firstPage: t("admin.trade.list.firstPage", "First page"),
        goToPage: t("admin.trade.list.gotoPage", "Go to page"),
        lastPage: t("admin.trade.list.lastPage", "Last page"),
        navigationLabel: t("admin.trade.list.pagination", "Pagination"),
        nextPage: t("admin.trade.list.nextPage", "Next page"),
        pageRange: (from, to, total) =>
          t("admin.trade.list.pageRange", "{{from}}-{{to}} of {{total}} records", { from, to, total }),
        previousPage: t("admin.trade.list.prevPage", "Previous page"),
        rowsPerPage: t("admin.trade.list.pageSizeLabel", "Rows per page"),
      }}
      loading={loading}
      onPageChange={(next) => onJump(next)}
      onPageSizeChange={onPageSizeChange}
      page={page}
      pageSize={pageSize}
      pageSizeOptions={pageSizeOptions}
      totalItems={totalItems}
      totalPages={totalPages}
    />
  );
}

export function DetailRow({ label, children }: { label: ReactNode; children: ReactNode }) {
  return (
    <div>
      <dt className="text-xs font-medium text-[var(--sdk-color-text-muted)]">{label}</dt>
      <dd className="mt-1 break-all text-sm text-[var(--sdk-color-text-primary)]">{children}</dd>
    </div>
  );
}

export interface TradeStatusOption {
  /** i18n key for the option label, resolved through the trade admin bundle. */
  labelKey: string;
  value: string;
}

/** Select styled to match the design system field tokens. */
export function TradeStatusSelect({
  ariaLabel,
  className,
  options,
  placeholder,
  value,
  onChange,
}: {
  ariaLabel: string;
  className?: string;
  options: TradeStatusOption[];
  placeholder: string;
  value: string;
  onChange: (value: string) => void;
}) {
  const { t } = useTradeAdminI18n();
  // Fill the parent by default; callers may pass an explicit width class
  // (for example `w-36` inside a horizontal filter row) to override it.
  const widthClass = className?.includes("w-") ? "" : "w-full";
  return (
    <select
      aria-label={ariaLabel}
      className={`h-9 ${widthClass} rounded-[var(--sdk-radius-field)] border border-[var(--sdk-color-border-default)] bg-[var(--sdk-color-surface-panel)] px-3 text-sm text-[var(--sdk-color-text-primary)] outline-none transition-colors focus-visible:border-[var(--sdk-color-brand-primary)] ${className ?? ""}`}
      value={value}
      onChange={(event) => onChange(event.target.value)}
    >
      <option value="">{placeholder}</option>
      {options.map((option) => (
        <option key={option.value} value={option.value}>{t(option.labelKey, option.value)}</option>
      ))}
    </select>
  );
}
