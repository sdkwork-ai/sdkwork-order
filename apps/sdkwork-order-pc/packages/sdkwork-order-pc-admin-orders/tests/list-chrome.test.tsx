import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  AdminFilterField,
  AdminFilterGrid,
  AdminFilterPanel,
  AdminListPagination,
  AdminPageHeader,
} from "../src/components/list-chrome";

// The workspace vitest config does not enable globals, so testing-library
// cannot auto-cleanup between tests; unmount explicitly to keep queries
// unambiguous across tests in the same file.
afterEach(cleanup);

const labels = {
  firstPage: "First page",
  goToPage: "Go to page",
  lastPage: "Last page",
  navigationLabel: "Pagination",
  nextPage: "Next page",
  pageRange: (from: number, to: number, total: number) => `${from}-${to} of ${total}`,
  previousPage: "Previous page",
  rowsPerPage: "Rows per page",
};

function renderPagination(overrides: Partial<Parameters<typeof AdminListPagination>[0]> = {}) {
  const onPageChange = vi.fn();
  const onPageSizeChange = vi.fn();
  render(
    <AdminListPagination
      labels={labels}
      onPageChange={onPageChange}
      onPageSizeChange={onPageSizeChange}
      page={2}
      pageSize={20}
      totalItems={95}
      totalPages={5}
      {...overrides}
    />,
  );
  return { onPageChange, onPageSizeChange };
}

describe("AdminPageHeader", () => {
  it("renders title, icon, description, meta, and actions", () => {
    render(
      <AdminPageHeader
        actions={<button type="button">Refresh</button>}
        description="Page description"
        icon={<span data-testid="page-icon" />}
        meta="12 records"
        title="Order supervision"
      />,
    );

    expect(screen.getByRole("heading", { level: 1, name: "Order supervision" })).toBeInTheDocument();
    expect(screen.getByText("Page description")).toBeInTheDocument();
    expect(screen.getByText("12 records")).toBeInTheDocument();
    expect(screen.getByTestId("page-icon")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeInTheDocument();
  });
});

describe("AdminFilterGrid", () => {
  it("labels each field accessibly without nesting controls in a label", () => {
    render(
      <AdminFilterGrid>
        <AdminFilterField label="Status">
          <select aria-label="Status" defaultValue="">
            <option value="">All statuses</option>
          </select>
        </AdminFilterField>
      </AdminFilterGrid>,
    );

    expect(screen.getByLabelText("Status")).toBeInTheDocument();
    expect(screen.getByText("Status")).toBeInTheDocument();
  });
});

describe("AdminFilterPanel", () => {
  it("keeps secondary filters collapsed until the operator expands them", () => {
    render(
      <AdminFilterPanel
        advanced={(
          <AdminFilterGrid>
            <AdminFilterField label="Advanced filter">
              <input aria-label="Advanced filter" />
            </AdminFilterField>
          </AdminFilterGrid>
        )}
        advancedCount={2}
        advancedLabel="More filters"
        collapsedLabel="Fewer filters"
      >
        <input aria-label="Primary filter" />
      </AdminFilterPanel>,
    );

    expect(screen.getByLabelText("Primary filter")).toBeVisible();
    expect(screen.getByLabelText("Advanced filter")).not.toBeVisible();

    const toggle = screen.getByRole("button", { name: /More filters/u });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(within(toggle).getByText("2")).toBeInTheDocument();

    fireEvent.click(toggle);

    expect(screen.getByLabelText("Advanced filter")).toBeVisible();
    const collapse = screen.getByRole("button", { name: /Fewer filters/u });
    expect(collapse).toHaveAttribute("aria-expanded", "true");

    fireEvent.click(collapse);
    expect(screen.getByLabelText("Advanced filter")).not.toBeVisible();
  });

  it("renders no expansion toggle when there are no secondary filters", () => {
    render(
      <AdminFilterPanel advancedLabel="More filters" collapsedLabel="Fewer filters">
        <input aria-label="Primary filter" />
      </AdminFilterPanel>,
    );

    expect(screen.queryByRole("button", { name: /More filters/u })).not.toBeInTheDocument();
  });
});

describe("AdminListPagination", () => {
  it("renders the row range and every navigation control in one group", () => {
    renderPagination();

    expect(screen.getByText("21-40 of 95")).toBeInTheDocument();

    const pagination = screen.getByRole("navigation", { name: "Pagination" });
    expect(within(pagination).getByRole("button", { name: "First page" })).toBeInTheDocument();
    expect(within(pagination).getByRole("button", { name: "Previous page" })).toBeInTheDocument();
    expect(within(pagination).getByRole("button", { name: "Next page" })).toBeInTheDocument();
    expect(within(pagination).getByRole("button", { name: "Last page" })).toBeInTheDocument();
    expect(within(pagination).getByLabelText("Go to page")).toHaveValue("2");
  });

  it("navigates to the adjacent, first, and last page", () => {
    const { onPageChange } = renderPagination();

    fireEvent.click(screen.getByRole("button", { name: "Next page" }));
    fireEvent.click(screen.getByRole("button", { name: "Previous page" }));
    fireEvent.click(screen.getByRole("button", { name: "First page" }));
    fireEvent.click(screen.getByRole("button", { name: "Last page" }));

    expect(onPageChange.mock.calls.map(([page]) => page)).toEqual([3, 1, 1, 5]);
  });

  it("jumps to a typed page and ignores out-of-range input", () => {
    const { onPageChange } = renderPagination();
    const input = screen.getByLabelText("Go to page");

    fireEvent.change(input, { target: { value: "4" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onPageChange).toHaveBeenCalledWith(4);

    onPageChange.mockClear();
    fireEvent.change(input, { target: { value: "9" } });
    fireEvent.blur(input);
    expect(onPageChange).not.toHaveBeenCalled();
    expect(input).toHaveValue("2");
  });

  it("changes the page size", () => {
    const { onPageSizeChange } = renderPagination();

    fireEvent.change(screen.getByLabelText("Rows per page"), { target: { value: "50" } });

    expect(onPageSizeChange).toHaveBeenCalledWith(50);
  });

  it("disables backwards navigation on the first page and forwards navigation on the last page", () => {
    const { rerender } = render(
      <AdminListPagination
        labels={labels}
        onPageChange={vi.fn()}
        onPageSizeChange={vi.fn()}
        page={1}
        pageSize={20}
        totalItems={20}
        totalPages={1}
      />,
    );

    expect(screen.getByRole("button", { name: "First page" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Previous page" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Next page" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Last page" })).toBeDisabled();

    rerender(
      <AdminListPagination
        labels={labels}
        onPageChange={vi.fn()}
        onPageSizeChange={vi.fn()}
        page={3}
        pageSize={20}
        totalItems={95}
        totalPages={5}
      />,
    );

    expect(screen.getByRole("button", { name: "First page" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Previous page" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Next page" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Last page" })).toBeEnabled();
  });
});
