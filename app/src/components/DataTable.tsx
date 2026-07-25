/**
 * DataTable — generic table for Pools/Lending (DESIGN.md: 13px mono data,
 * row hover = subtle elevated fill, no lift; hairline borders only).
 * Supports an optional expanded action panel row below a data row.
 */
import type { ReactNode } from 'react';

export interface Column<T> {
  readonly key: string;
  readonly header: string;
  /** Right-align numeric columns so tabular figures line up (DESIGN.md). */
  readonly align?: 'left' | 'right';
  readonly render: (row: T) => ReactNode;
}

export interface DataTableProps<T> {
  /** Screen-reader caption (visually hidden). */
  readonly caption: string;
  readonly columns: readonly Column<T>[];
  readonly rows: readonly T[];
  readonly rowKey: (row: T) => string;
  /** When set for a row key, an expanded panel row is rendered below it. */
  readonly expandedKey?: string | null;
  readonly renderExpanded?: (row: T) => ReactNode;
}

export function DataTable<T>({
  caption,
  columns,
  rows,
  rowKey,
  expandedKey = null,
  renderExpanded,
}: DataTableProps<T>): JSX.Element {
  return (
    <div className="data-table-wrap">
      <table className="data-table">
        <caption>{caption}</caption>
        <thead>
          <tr>
            {columns.map((column) => (
              <th
                key={column.key}
                scope="col"
                className={column.align === 'right' ? 'cell-right' : undefined}
              >
                {column.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => {
            const key = rowKey(row);
            const expanded = expandedKey === key && renderExpanded !== undefined;
            return [
              <tr key={key} className="data-row">
                {columns.map((column) => (
                  <td
                    key={column.key}
                    className={column.align === 'right' ? 'cell-right' : undefined}
                  >
                    {column.render(row)}
                  </td>
                ))}
              </tr>,
              expanded ? (
                <tr key={`${key}-expanded`} className="row-expand">
                  <td colSpan={columns.length}>{renderExpanded(row)}</td>
                </tr>
              ) : null,
            ];
          })}
        </tbody>
      </table>
    </div>
  );
}
