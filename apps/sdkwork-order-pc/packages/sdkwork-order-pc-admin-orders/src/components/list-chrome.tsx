import { useEffect, useId, useState, type ReactNode } from "react";
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  SlidersHorizontal,
} from "lucide-react";
import { Button } from "@sdkwork/ui-pc-react";

/**
 * Shared list-page chrome for the order administration surfaces.
 *
 * The order supervision screen (`@sdkwork/order-pc-admin-orders`) and the
 * trading center screens (`@sdkwork/order-pc-admin-trade`) render the same
 * list layout: a page title block, a filter card, and a table footer with
 * pagination. The trading center depends on this package, so the visual
 * primitives live here instead of being copied into both packages.
 *
 * Every component is presentation-only: labels, icons, and callbacks are
 * injected by the owning screen, which keeps the package free of host copy
 * and lets each screen resolve its own locale bundle.
 */

export interface AdminPageHeaderProps {
  actions?: ReactNode;
  description?: ReactNode;
  icon?: ReactNode;
  meta?: ReactNode;
  title: ReactNode;
}

/**
 * Single-line admin page heading.
 *
 * The title, record count, and description share one baseline so the table
 * starts higher on the screen. The description is clamped to one truncated
 * line on wide screens and dropped entirely on narrow ones; the full text
 * stays available as the tooltip.
 */
export function AdminPageHeader({
  actions,
  description,
  icon,
  meta,
  title,
}: AdminPageHeaderProps) {
  const descriptionText = typeof description === "string" ? description : undefined;
  return (
    <header
      className="flex flex-wrap items-center gap-x-3 gap-y-2"
      data-sdk-region="admin-page-header"
    >
      {icon ? (
        <span
          aria-hidden="true"
          className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[var(--sdk-color-brand-primary-soft)] text-[var(--sdk-color-brand-primary)]"
          data-sdk-region="admin-page-header-icon"
        >
          {icon}
        </span>
      ) : null}
      <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2.5 gap-y-1">
        <h1 className="truncate text-base font-semibold tracking-tight text-[var(--sdk-color-text-primary)]">
          {title}
        </h1>
        {meta ? (
          <span
            className="whitespace-nowrap text-xs font-medium text-[var(--sdk-color-text-muted)]"
            data-sdk-region="admin-page-header-meta"
          >
            {meta}
          </span>
        ) : null}
        {description ? (
          <span
            className="hidden min-w-0 max-w-[30rem] truncate text-xs text-[var(--sdk-color-text-muted)] lg:inline"
            title={descriptionText}
          >
            {description}
          </span>
        ) : null}
      </div>
      {actions ? (
        <div className="ml-auto flex shrink-0 flex-wrap items-center gap-2" data-sdk-region="admin-page-header-actions">
          {actions}
        </div>
      ) : null}
    </header>
  );
}

export interface AdminFilterPanelProps {
  /** Primary controls, always visible in the single filter row. */
  children: ReactNode;
  /** Secondary controls revealed by the toggle; omit to hide the toggle. */
  advanced?: ReactNode;
  /** Number of active secondary filters, shown as a badge on the toggle. */
  advancedCount?: number;
  advancedLabel: string;
  collapsedLabel: string;
  actions?: ReactNode;
  className?: string;
}

/**
 * One-row filter toolbar with progressive disclosure.
 *
 * Primary controls and the query/reset actions stay on one line; every
 * secondary condition lives behind a "more filters" toggle instead of
 * permanently occupying two or three rows above the table. The expanded
 * panel stays mounted and is hidden with the `hidden` attribute so form
 * state and current values survive collapsing.
 */
export function AdminFilterPanel({
  actions,
  advanced,
  advancedCount = 0,
  advancedLabel,
  children,
  className,
  collapsedLabel,
}: AdminFilterPanelProps) {
  const [expanded, setExpanded] = useState(false);
  const advancedId = useId();
  return (
    <section
      className={[
        "rounded-[var(--sdk-radius-control)] border border-[var(--sdk-color-border-default)] bg-[var(--sdk-color-surface-panel)] p-2 shadow-[var(--sdk-shadow-sm)]",
        className ?? "",
      ].join(" ")}
      data-sdk-region="admin-filter-panel"
      data-state={expanded ? "expanded" : "collapsed"}
    >
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">{children}</div>
        <div className="flex shrink-0 items-center gap-2">
          {actions}
          {advanced ? (
            <Button
              aria-controls={advancedId}
              aria-expanded={expanded}
              className="h-9 px-3"
              type="button"
              variant="ghost"
              onClick={() => setExpanded((current) => !current)}
            >
              <SlidersHorizontal aria-hidden="true" className="mr-1.5 h-4 w-4" />
              {expanded ? collapsedLabel : advancedLabel}
              {advancedCount > 0 ? (
                <span className="ml-1.5 rounded-full bg-[var(--sdk-color-brand-primary-soft)] px-1.5 text-xs font-semibold text-[var(--sdk-color-brand-primary)]">
                  {advancedCount}
                </span>
              ) : null}
              <ChevronDown
                aria-hidden="true"
                className={`ml-1.5 h-4 w-4 transition-transform ${expanded ? "rotate-180" : ""}`}
              />
            </Button>
          ) : null}
        </div>
      </div>
      {advanced ? (
        <div
          className="mt-2 border-t border-[var(--sdk-color-border-subtle)] pt-3"
          hidden={!expanded}
          id={advancedId}
        >
          {advanced}
        </div>
      ) : null}
    </section>
  );
}

export interface AdminFilterGridProps {
  children: ReactNode;
  /** Extra columns for wide screens; defaults to four. */
  columns?: 2 | 3 | 4;
  className?: string;
}

const filterGridColumnsClassName = {
  2: 'sm:grid-cols-2',
  3: 'sm:grid-cols-2 xl:grid-cols-3',
  4: 'sm:grid-cols-2 xl:grid-cols-4',
} as const;

/**
 * Responsive field grid used inside `AdminFilterPanel`.
 *
 * Fields stack on phones, split into two columns on tablets, and expand to
 * the requested column count on wide screens.
 */
export function AdminFilterGrid({ children, className, columns = 4 }: AdminFilterGridProps) {
  return (
    <div
      className={[
        "grid min-w-0 flex-1 grid-cols-1 items-end gap-3",
        filterGridColumnsClassName[columns],
        className ?? "",
      ].join(" ")}
      data-sdk-region="admin-filter-grid"
    >
      {children}
    </div>
  );
}

export interface AdminFilterFieldProps {
  children: ReactNode;
  className?: string;
  label: ReactNode;
}

/**
 * A single labelled filter field inside `AdminFilterGrid`.
 *
 * Rendered as a group rather than a `<label>` so a field may host multiple
 * controls (date range, quick-range buttons) without nesting buttons inside a
 * label. Each control carries its own `aria-label`.
 */
export function AdminFilterField({ children, className, label }: AdminFilterFieldProps) {
  return (
    <div className={["flex min-w-0 flex-col gap-1.5", className ?? ""].join(" ")} role="group">
      <span className="text-xs font-medium leading-5 text-[var(--sdk-color-text-secondary)]">
        {label}
      </span>
      {children}
    </div>
  );
}

export interface AdminListPaginationLabels {
  firstPage: string;
  lastPage: string;
  navigationLabel: string;
  nextPage: string;
  previousPage: string;
  rowsPerPage: string;
  /** Renders the visible row range, e.g. `1-20 of 340`. */
  pageRange: (from: number, to: number, total: number) => string;
  goToPage: string;
}

export interface AdminListPaginationProps {
  labels: AdminListPaginationLabels;
  loading?: boolean;
  onPageChange: (page: number) => void;
  onPageSizeChange: (pageSize: number) => void;
  page: number;
  pageSize: number;
  pageSizeOptions?: number[];
  totalItems: number;
  totalPages: number;
}

const DEFAULT_PAGE_SIZE_OPTIONS = [10, 20, 50, 100];

/**
 * Table footer pagination for the order administration lists.
 *
 * The footer keeps the row range on the left and one unbroken control group
 * on the right. Previous/next jump buttons, the page-size selector, and the
 * first/last buttons deliberately live in a single segmented control: the
 * previous implementation used a five-column grid for six children, so the
 * last-page button wrapped onto a second row at every width.
 */
export function AdminListPagination({
  labels,
  loading = false,
  onPageChange,
  onPageSizeChange,
  page,
  pageSize,
  pageSizeOptions = DEFAULT_PAGE_SIZE_OPTIONS,
  totalItems,
  totalPages,
}: AdminListPaginationProps) {
  const [pageInput, setPageInput] = useState(String(page));
  useEffect(() => setPageInput(String(page)), [page]);

  const safeTotalPages = Math.max(1, totalPages);
  const safePage = Math.min(Math.max(1, page), safeTotalPages);
  const from = totalItems === 0 ? 0 : (safePage - 1) * pageSize + 1;
  const to = Math.min(safePage * pageSize, totalItems);

  const commitPage = () => {
    const next = Number(pageInput);
    if (Number.isInteger(next) && next >= 1 && next <= safeTotalPages) {
      onPageChange(next);
      return;
    }
    setPageInput(String(safePage));
  };

  const paginationButtonClassName =
    "h-9 w-8 shrink-0 rounded-none border-0 bg-transparent text-[var(--sdk-color-text-secondary)] hover:bg-[var(--sdk-color-brand-primary-soft)] hover:text-[var(--sdk-color-text-primary)]";

  return (
    <div className="flex w-full min-w-0 flex-wrap items-center justify-between gap-x-4 gap-y-2">
      <p
        className="min-w-0 flex-1 truncate text-sm tabular-nums text-[var(--sdk-color-text-secondary)]"
        data-sdk-region="admin-list-range"
      >
        {labels.pageRange(from, to, totalItems)}
      </p>

      <div className="flex shrink-0 items-center gap-2">
        <label className="flex items-center gap-1.5 text-sm text-[var(--sdk-color-text-secondary)]">
          <span className="hidden whitespace-nowrap md:inline">{labels.rowsPerPage}</span>
          <select
            aria-label={labels.rowsPerPage}
            className="h-9 w-[4.5rem] cursor-pointer rounded-[var(--sdk-radius-field)] border border-[var(--sdk-color-border-default)] bg-[var(--sdk-color-surface-panel)] px-2 text-sm tabular-nums text-[var(--sdk-color-text-primary)] outline-none transition-colors focus-visible:border-[var(--sdk-color-brand-primary)]"
            value={pageSize}
            onChange={(event) => onPageSizeChange(Number(event.target.value))}
          >
            {pageSizeOptions.map((option) => (
              <option key={option} value={option}>{option}</option>
            ))}
          </select>
        </label>

        <nav
          aria-label={labels.navigationLabel}
          className="flex items-center overflow-hidden rounded-[var(--sdk-radius-field)] border border-[var(--sdk-color-border-default)] bg-[var(--sdk-color-surface-panel)]"
          data-sdk-region="admin-list-pagination"
        >
          <Button
            aria-label={labels.firstPage}
            className={paginationButtonClassName}
            disabled={safePage <= 1 || loading}
            size="icon"
            title={labels.firstPage}
            type="button"
            variant="ghost"
            onClick={() => onPageChange(1)}
          >
            <ChevronsLeft aria-hidden="true" className="h-4 w-4" />
          </Button>
          <Button
            aria-label={labels.previousPage}
            className={paginationButtonClassName}
            disabled={safePage <= 1 || loading}
            size="icon"
            title={labels.previousPage}
            type="button"
            variant="ghost"
            onClick={() => onPageChange(safePage - 1)}
          >
            <ChevronLeft aria-hidden="true" className="h-4 w-4" />
          </Button>

          <span className="flex items-center gap-1 border-x border-[var(--sdk-color-border-default)] px-1.5">
            <input
              aria-label={labels.goToPage}
              className="h-7 w-10 rounded-[var(--sdk-radius-control)] border border-transparent bg-transparent text-center text-sm tabular-nums text-[var(--sdk-color-text-primary)] outline-none transition-colors hover:border-[var(--sdk-color-border-default)] focus-visible:border-[var(--sdk-color-brand-primary)]"
              inputMode="numeric"
              value={pageInput}
              onBlur={commitPage}
              onChange={(event) => setPageInput(event.target.value.replace(/\D/g, ""))}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  commitPage();
                }
              }}
            />
            <span aria-hidden="true" className="whitespace-nowrap text-xs tabular-nums text-[var(--sdk-color-text-muted)]">
              / {safeTotalPages}
            </span>
          </span>

          <Button
            aria-label={labels.nextPage}
            className={paginationButtonClassName}
            disabled={safePage >= safeTotalPages || loading}
            size="icon"
            title={labels.nextPage}
            type="button"
            variant="ghost"
            onClick={() => onPageChange(safePage + 1)}
          >
            <ChevronRight aria-hidden="true" className="h-4 w-4" />
          </Button>
          <Button
            aria-label={labels.lastPage}
            className={paginationButtonClassName}
            disabled={safePage >= safeTotalPages || loading}
            size="icon"
            title={labels.lastPage}
            type="button"
            variant="ghost"
            onClick={() => onPageChange(safeTotalPages)}
          >
            <ChevronsRight aria-hidden="true" className="h-4 w-4" />
          </Button>
        </nav>
      </div>
    </div>
  );
}
