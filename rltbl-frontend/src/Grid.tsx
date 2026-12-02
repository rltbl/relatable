import React from "react";

import {
  CellArray,
  CellClickedEventArgs,
  CompactSelection,
  DataEditor, DataEditorProps, DataEditorRef,
  DrawCellCallback,
  EditableGridCell, GridCell, GridCellKind,
  GridColumn,
  GridColumnIcon,
  GridSelection,
  Highlight,
  Rectangle,
  type Item
} from "@glideapps/glide-data-grid";
import "@glideapps/glide-data-grid/dist/index.css";

import parse from 'html-react-parser';
import { debounce, isObject } from "lodash";
import range from "lodash/range.js";
import chunk from "lodash/chunk.js";
import { useLayer } from "react-laag";

import DropdownCell from "./Dropdown.tsx";

// Reltable types.
type Cell = {
  value: any,
  text: string,
}
type Row = {
  id: number,
  order: number,
  cells: Cell[],
};
type Column = {
  title: string,
  id: string,
  grow: number,
  kind: string,
};
type Cursor = {
  table: string,
  row: number,
  column: string,
};
type UserCursor = {
  name: string,
  color: string,
  cursor: Cursor,
  datetime: string,
};

type RowCallback<T> = (range: Item) => Promise<readonly T[]>;
type RowToCell<T> = (row: T, col: number) => GridCell;
type RowEditedCallback<T> = (cell: Item, newVal: EditableGridCell, rowData: T) => T | undefined;
function useAsyncData<TRowType>(
  dataRef: React.MutableRefObject<TRowType[]>,
  pageSize: number,
  maxConcurrency: number,
  getRowData: RowCallback<TRowType>,
  toCell: RowToCell<TRowType>,
  onEdited: RowEditedCallback<TRowType>,
  gridRef: React.MutableRefObject<DataEditorRef | null>
): Pick<DataEditorProps, "getCellContent" | "onVisibleRegionChanged" | "onCellEdited" | "getCellsForSelection"> {
  pageSize = Math.max(pageSize, 1);
  const loadingRef = React.useRef(CompactSelection.empty());

  const [visiblePages, setVisiblePages] = React.useState<Rectangle>({ x: 0, y: 0, width: 0, height: 0 });
  const visiblePagesRef = React.useRef(visiblePages);
  visiblePagesRef.current = visiblePages;

  const onVisibleRegionChanged: NonNullable<DataEditorProps["onVisibleRegionChanged"]> = React.useCallback(r => {
    setVisiblePages(cv => {
      if (r.x === cv.x && r.y === cv.y && r.width === cv.width && r.height === cv.height) return cv;
      return r;
    });
  }, []);

  const getCellContent = React.useCallback<DataEditorProps["getCellContent"]>(
    cell => {
      const [col, row] = cell;
      const rowData: TRowType | undefined = dataRef.current[row];
      if (rowData !== undefined) {
        return toCell(rowData, col);
      }
      return {
        kind: GridCellKind.Loading,
        allowOverlay: false,
      };
    },
    [dataRef, toCell]
  );

  const loadPage = React.useCallback(
    async (page: number) => {
      loadingRef.current = loadingRef.current.add(page);
      const startIndex = page * pageSize;
      const d = await getRowData([startIndex, (page + 1) * pageSize]);

      const vr = visiblePagesRef.current;

      const damageList: { cell: [number, number] }[] = [];
      const data = dataRef.current;
      for (const [i, element] of d.entries()) {
        data[i + startIndex] = element;
        for (let col = vr.x; col <= vr.x + vr.width; col++) {
          damageList.push({
            cell: [col, i + startIndex],
          });
        }
      }
      gridRef.current?.updateCells(damageList);
    },
    [dataRef, getRowData, gridRef, pageSize]
  );

  const getCellsForSelection = React.useCallback(
    (r: Rectangle): (() => Promise<CellArray>) => {
      return async () => {
        const firstPage = Math.max(0, Math.floor(r.y / pageSize));
        const lastPage = Math.floor((r.y + r.height) / pageSize);

        for (const pageChunk of chunk(
          range(firstPage, lastPage + 1).filter(i => !loadingRef.current.hasIndex(i)),
          maxConcurrency
        )) {
          await Promise.allSettled(pageChunk.map(loadPage));
        }

        const result: GridCell[][] = [];

        for (let y = r.y; y < r.y + r.height; y++) {
          const row: GridCell[] = [];
          for (let x = r.x; x < r.x + r.width; x++) {
            row.push(getCellContent([x, y]));
          }
          result.push(row);
        }

        return result;
      };
    },
    [getCellContent, loadPage, maxConcurrency, pageSize]
  );

  React.useEffect(() => {
    const r = visiblePages;
    const firstPage = Math.max(0, Math.floor((r.y - pageSize / 2) / pageSize));
    const lastPage = Math.floor((r.y + r.height + pageSize / 2) / pageSize);
    for (const page of range(firstPage, lastPage + 1)) {
      if (loadingRef.current.hasIndex(page)) continue;
      void loadPage(page);
    }
  }, [loadPage, pageSize, visiblePages]);

  const onCellEdited = React.useCallback(
    (cell: Item, newVal: EditableGridCell) => {
      const [, row] = cell;
      const current = dataRef.current[row];
      if (current === undefined) return;

      const result = onEdited(cell, newVal, current);
      if (result !== undefined) {
        dataRef.current[row] = result;
      }
    },
    [dataRef, onEdited]
  );

  return {
    getCellContent,
    onVisibleRegionChanged,
    onCellEdited,
    getCellsForSelection,
  };
}


export default function Grid(grid_args: { rltbl: any, height: number }) {
  const rltbl = grid_args.rltbl;
  const site = rltbl.site;
  const grid = rltbl.grid || { freezeColumns: 0 };
  const result = rltbl.result;
  const table = result.table.table;
  const height = grid_args.height;

  const editable = rltbl.page.editable;

  const [numRows, setNumRows] = React.useState(result.range.total);

  const columns: Column[] = React.useMemo(() => {
    return Object.values(result.columns)
      .map((x: any) => {
        var c = {
          title: x.label || x.column,
          id: x.column,
          grow: 1,
          kind: x.kind,
          hasMenu: true,
        };
        var selected = false;
        for (var i = 0; i < result.select.filters.length; i++) {
          const filter = result.select.filters[i];
          if (filter.column === x.column) {
            selected = true;
            break;
          }
        }
        for (i = 0; i < result.select.order_by.length; i++) {
          const column = result.select.order_by[i][0];
          if (column === x.column) {
            selected = true;
            break;
          }
        }
        if (selected) {
          c.icon = GridColumnIcon.HeaderLookup;
        }
        return c;
      })
  }, [result]);

  const columnIndex: Map<string, number> = React.useMemo(() => {
    return new Map(
      columns.map((c, i) => [c.id, i])
    );
  }, [columns]);

  // console.log("TABLE", table);
  // console.log("COLUMNS", columns);
  // console.log("SITE", site);
  const [cursor, setCursor] = React.useState<Cursor>({ table: table, row: 0, column: columns[0].id });

  const gridRef = React.useRef<DataEditorRef | null>(null);
  window.rltbl.gridRef = gridRef;

  const dataRef = React.useRef<Row[]>([]);
  const idRowRef = React.useRef<Map<number, number>>(new Map());
  const change_id = React.useRef<number>(0);

  const [highlightRegions, setHighlightRegions] = React.useState<Highlight[]>([]);
  const [activeCell, setActiveCell] = React.useState<boolean>(false);

  const updateCursors = React.useCallback((users: Map<string, UserCursor>) => {
    // WARN: This is hack to work around a bug
    // where the user's selection is reset while editing a cell.
    if (activeCell) {
      return;
    }
    setHighlightRegions(
      Object.values(users)
        .filter((x: UserCursor) => x.cursor.table === table)
        .map((x: UserCursor): Highlight => {
          return {
            color: x.color + '33',
            range: {
              x: columnIndex.get(x.cursor.column) ?? 0,
              y: idRowRef.current.get(x.cursor.row) ?? -1,
              width: 1,
              height: 1,
            },
          }
        }
        )
    );
  }, [table, columnIndex, idRowRef, activeCell]);

  const getRowData = React.useCallback(async (r: Item) => {
    const first = r[0];
    const last = r[1];
    const limit = last - first;
    const params = new URLSearchParams(document.location.search);
    params.set("limit", String(limit));
    params.set("offset", String(first));
    const url = `${site.root}/${rltbl.page.path}/${table}.json?${params.toString()}`;
    // console.log("getRowData: " + url);
    try {
      const response = await fetch(url);
      if (!response.ok) {
        throw new Error(`Response status: ${response.status}`);
      }
      const data = await response.json();
      change_id.current = data["result"]["table"]["change_id"];
      const rows = data["result"]["rows"];
      if (rows.length > 0) {
        setNumRows(data["result"]["range"]["total"]);
      }
      var i = first;
      for (const row of rows) {
        idRowRef.current.set(row.id, i);
        i++;
      }
      updateCursors(data["site"]["users"]);
      return rows;
    } catch (error) {
      console.error(error.message);
    }
  }, [site, change_id, rltbl.page.path, table, updateCursors, setNumRows, idRowRef]);

  // Fetch data updated since we started.
  const pollData = React.useCallback(async () => {
    if (!dataRef.current) { return; }
    const params = new URLSearchParams(document.location.search);
    params.set("_change_id", `gt.${change_id.current}`);
    params.delete("limit");
    params.delete("offset");
    const url = `${site.root}/${rltbl.page.path}/${table}.json?${params.toString()}`;
    // console.log("pollData: " + url);
    var rows: Row[] = [];
    try {
      const response = await fetch(url);
      if (!response.ok) {
        throw new Error(`Response status: ${response.status}`);
      }
      const data = await response.json();
      change_id.current = data["result"]["table"]["change_id"];
      updateCursors(data["site"]["users"]);
      rows = data["result"]["rows"] as Row[];
    } catch (error) {
      console.error(error.message);
    }

    // Match rows to the grid by _id and re-render them.
    // TODO: Why do I need to updateCells? It should be automatic.
    const damageList: { cell: [number, number] }[] = [];
    for (const row of rows) {
      var r = 0;
      for (r = 0; r < numRows; r++) {
        const data = dataRef.current[r];
        if (!data) { continue; }
        if (data.id === row.id) { break; }
      }
      dataRef.current[r] = row;
      for (var c = 0; c < columns.length; c++) {
        damageList.push({
          cell: [c, r],
        });
      }
    }
    gridRef.current?.updateCells(damageList);
  }, [site, rltbl.page.path, table, columns, numRows, updateCursors, dataRef, gridRef]);

  // Poll for new data.
  React.useEffect(() => {
    if (editable === true) {
      const interval = setInterval(pollData, 5000);
      return () => clearInterval(interval);
    }
  }, [pollData, dataRef]);

  // Scroll to selection
  React.useEffect(() => {
    setTimeout(() => {
      const y = rltbl.page.selection?.[1];
      if (y > 0) {
        gridRef.current?.scrollTo(0, y, "vertical", 0, Math.max(0, height - 200));
      }
    }, 100);
  }, [rltbl, height, gridRef]);

  const cols = React.useMemo<readonly GridColumn[]>(() => {
    return columns;
  }, [columns])

  const toCell: RowToCell<Row> = React.useCallback((rowData, col) => {
    const column_name = columns[col].id;
    const kind = columns[col].kind;
    const text = rowData.cells[column_name].text;
    if (kind === "dropdown") {
      return {
        kind: GridCellKind.Custom,
        allowOverlay: editable,
        copyData: text,
        data: {
          kind: "dropdown-cell",
          value: text,
          row: rowData.id,
          column: column_name,
          entry: null,
        },
      };
    } else if (kind === "image") {
      return {
        kind: GridCellKind.Image,
        data: [text],
        allowOverlay: false,
        displayData: [text],
      };
    }
    return {
      kind: GridCellKind.Text,
      data: String(text),
      allowOverlay: editable,
      displayData: String(text),
    };
  }, [site, columns]);

  const onCellEdited: RowEditedCallback<Row> = React.useCallback((cell, newVal, rowData) => {
    // console.log("EDITED CELL", cell, newVal, rowData);
    const [col] = cell;
    var value = "UNDEFINED";
    if (newVal.kind === GridCellKind.Text) {
      value = newVal.data;
    } else if (newVal.kind === GridCellKind.Custom && newVal.data["kind"] === "dropdown-cell") {
      value = newVal.data["value"];
    }
    if (value === "UNDEFINED") return;
    rowData.cells[columns[col].id].value = value;
    rowData.cells[columns[col].id].text = value;

    return rowData;
  }, [columns]);

  const async_args = useAsyncData<Row>(
    dataRef,
    100,
    5,
    getRowData,
    toCell,
    onCellEdited,
    gridRef
  );

  const [gridSelection, setGridSelection] = React.useState<GridSelection>(() => {
    // console.log("init selection", rltbl.page.selection);
    const selection = rltbl.page.selection;
    if (selection) {
      const x = selection[0];
      const y = selection[1];
      if (x >= 0 && y >= 0) {
        return {
          current: {
            cell: [x, y],
            range: {x: x, y: y, height: 1, width: 1},
            rangeStack: [],
          },
          rows: CompactSelection.empty().add(y),
          columns: CompactSelection.empty(),
        };
      } else if (y >= 0) {
        return {
          rows: CompactSelection.empty().add(y),
          columns: CompactSelection.empty(),
        };
      }
    }
    return {
      rows: CompactSelection.empty(),
      columns: CompactSelection.empty(),
    };
  });

  // Debounce postCursor to run after 1 second.
  // From https://www.developerway.com/posts/debouncing-in-react
  const postCursor = React.useCallback(() => {
    // console.log("POST CURSOR", cursor);
    fetch(`${site.root}/cursor`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
      },
      body: JSON.stringify(cursor)
    }).catch((error) => {
      console.error(error.message);
    });
  }, [site, cursor]);

  const postCursorRef = React.useRef<any>();
  React.useEffect(() => {
    postCursorRef.current = postCursor;
  }, [postCursor, postCursorRef]);

  const debouncedPostCursor = React.useMemo(() => {
    const func = () => {
      postCursorRef.current?.();
    }
    return debounce(func, 1000);
  }, [postCursorRef]);

  const onGridSelectionChange = React.useCallback((newSelection: GridSelection) => {
    setActiveCell(false);
    if (newSelection.current) {
      const [col, row] = newSelection.current.cell;
      const cursor: Cursor = {
        table: table,
        row: dataRef.current[row].id,
        column: columns[col].id
      };
      // console.log("NEW CURSOR", cursor);
      setCursor(cursor);
      debouncedPostCursor();
    }

    setGridSelection(newSelection);
  }, [table, columns, dataRef, debouncedPostCursor, setActiveCell]);

  // // The current displayed range
  const [visibleRange, setVisibleRange] = React.useState<Rectangle>({ x: 0, y: 0, width: 0, height: 0 });

  // Update the selection query parameter.
  const setSelection = React.useCallback((row_id: Number, column_name: string) => {
    var selection = String(row_id);
    if (column_name) {
      selection += ":" + column_name;
    }
    var params = new URLSearchParams(document.location.search);
    params.set("selection", selection);
    var url = `${site.root}/${rltbl.page.path}/${table}?${params.toString()}`;
    window.history.replaceState({}, "", url);
    
  }, [gridSelection])

  const setOffset = React.useCallback(() => {
    if (!visibleRange) {
      return;
    }
    const params = new URLSearchParams(document.location.search);
    if (visibleRange.y === 0) {
      params.delete("offset");
    } else {
      params.set("offset", String(visibleRange.y));
    }
    var url = `${site.root}/${rltbl.page.path}/${table}`;
    if (params.size > 0) {
      url += `?${params.toString()}`;
    }
    // if (window.location.hash) {
    //   url += window.location.hash;
    // }
    // console.log('visible region', range, url);
    window.history.replaceState({}, "", url);
  }, [site, rltbl, table, visibleRange]);

  const setOffsetRef = React.useRef<any>();
  React.useEffect(() => {
    setOffsetRef.current = setOffset;
  }, [setOffset, setOffsetRef]);

  const debouncedSetOffset = React.useMemo(() => {
    const func = () => {
      setOffsetRef.current?.();
    }
    return debounce(func, 1000);
  }, [setOffsetRef]);

  // // Update the offset as the user scrolls.
  const onScroll = React.useCallback((
    range: Rectangle,
    tx: number,
    ty: number,
    extras: { selected?: Item; freezeRegion?: Rectangle }
  ) => {
    setVisibleRange(range);
    async_args.onVisibleRegionChanged?.(range, tx, ty, extras);
    debouncedSetOffset();
  }, [async_args, setVisibleRange, debouncedSetOffset]);

  const onCellActivated = React.useCallback((cell: Item) => {
    setActiveCell(true);
  }, [setActiveCell]);

  const onCellsEdited = React.useCallback((newValues: readonly { location: Item; value: EditableGridCell }[]) => {
    // console.log("EDITED CELLS BEFORE", newValues);
    try {
      newValues = rltbl.onCellsEdited(newValues);
    } catch (e) { /* pass */ }
    // console.log("EDITED CELLS AFTER", newValues);

    const entry = newValues[0];
    var value = entry.value.data;
    if (isObject(value)) {
      value = value["value"];
    }
    const row = dataRef.current[entry.location[1]];
    const column = columns[entry.location[0]].id;
    // console.log(row, column, row.cells[column], value);
    // If value has not changed, don't POST.
    if (row.cells[column].value == value) {
      return;
    }
    const body = {
      row: row.id,
      column: column,
      value: value
    };
    console.log("POST", body);
    onCellEdited(entry.location, entry.value, dataRef.current[entry.location[1]]);

    site.undoable = true;
    site.redoable = false;
    window.rltbl.site.undoable = true;
    window.rltbl.site.redoable = false;
    document.getElementById("rltbl-undo")?.classList.remove("disabled");
    document.getElementById("rltbl-redo")?.classList.add("disabled");
    setOffset();

    // console.log("onCellsEdited body", body);
    fetch(`${site.root}/table/${table}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
      },
      body: JSON.stringify(body),
    }).then(() => {
      pollData();
    }).catch((error) => {
      console.error(error.message);
    });
  }, [rltbl, site, table, columns, dataRef, setOffset, onCellEdited]);

  // const onRowMoved = React.useCallback((from: number, to: number) => {
  //   console.log("ROW MOVED", from, to);
  //   // From https://github.com/glideapps/glide-data-grid/blob/main/packages/core/src/docs/examples/reorder-rows.stories.tsx
  //   // WARN: Might not be a good idea for large tables.
  //   const d = [...dataRef.current];
  //   const removed = d.splice(from, 1);
  //   d.splice(to, 0, ...removed);
  //   dataRef.current = d;
  // }, [dataRef]);

  // const onCellClicked = React.useCallback((cell: Item, event: CellClickedEventArgs) => {
  //     if (!dataRef.current) { return; }
  //     setShowMenu(undefined);

  //     const [col, row] = cell;
  //     const rowData = dataRef.current[row];
  //     if (!rowData) { return; }
  //     const cellData = rowData.cells[columns[col].id];
  //     if (!cellData) { return; }
  //     console.log("onCellClicked", cellData, event);

  //     if (cellData.messages) {
  //         setShowMenu({bounds:event.bounds, cell: cell, content: String(cellData.messages)});
  //     }
  // }, [dataRef]);

  const [showMenu, setShowMenu] = React.useState<{ bounds: Rectangle; content: React.JSX.Element }>();

  const onCellContextMenu = React.useCallback((cell: Item, event: CellClickedEventArgs) => {
    // console.log("onCellContextMenu", cell, event);
    if (!dataRef.current) { return; }

    const [col, row_index] = cell;
    const row = dataRef.current[row_index];
    if (col === -1) {
      setSelection(row.id, "");
      fetch(`${site.root}/row-menu/${table}/${row.id}`)
        .then((response) => { return response.text() })
        .then(text => {
          let content: React.JSX.Element = parse(text) as React.JSX.Element;
          setShowMenu({ bounds: event.bounds, content: content });
        });
    } else {
      const column = columns[col].id;
      setSelection(row.id, column);
      fetch(`${site.root}/cell-menu/${table}/${row.id}/${column}`)
        .then((response) => { return response.text() })
        .then(text => {
          let content: React.JSX.Element = parse(text) as React.JSX.Element;
          setShowMenu({ bounds: event.bounds, content: content });
        });
    }

    event.preventDefault();
    return false;
  }, [site, table, columns, dataRef]);

  const onHeaderMenuClick = React.useCallback((col: number, bounds: Rectangle) => {
    const column = columns[col].id;
    const params = new URLSearchParams(document.location.search);
    fetch(`${site.root}/column-menu/${table}/${column}?${params.toString()}`)
      .then((response) => { return response.text() })
      .then(text => {
        let content: React.JSX.Element = parse(text) as React.JSX.Element;
        setShowMenu({ bounds: bounds, content: content });
      });
    return false;
  }, [site, table, columns]);

  const { renderLayer, layerProps } = useLayer({
    isOpen: showMenu !== undefined,
    triggerOffset: 4,
    // onOutsideClick: () => {},
    onOutsideClick: () => setShowMenu(undefined),
    trigger: {
      getBounds: () => ({
        bottom: (showMenu?.bounds.y ?? 0) + (showMenu?.bounds.height ?? 0),
        height: showMenu?.bounds.height ?? 0,
        left: showMenu?.bounds.x ?? 0,
        right: (showMenu?.bounds.x ?? 0) + (showMenu?.bounds.width ?? 0),
        top: showMenu?.bounds.y ?? 0,
        width: showMenu?.bounds.width ?? 0,
      }),
    },
    placement: "bottom-start",
    auto: true,
    possiblePlacements: ["bottom-start", "bottom-end", "top-start", "top-end"],
  });

  // const drawCell: DrawCellCallback = React.useCallback((args, draw) => {
  //   draw(); // draw up front to draw over the cell
  //   if (!dataRef.current) { return; }
  //   const { ctx, rect, col, row } = args;
  //   const color = cursorRef.current[col + "," + row];
  //   if (!color) { return; };
  //   ctx.beginPath();
  //   ctx.rect(rect.x + 1, rect.y + 1, rect.width - 1, rect.height - 1);
  //   ctx.save();
  //   ctx.strokeStyle = color;
  //   ctx.stroke();
  //   ctx.restore();
  // }, []);

  // Draw a red triangle in upper-right, like Excel.
  const drawCell: DrawCellCallback = React.useCallback((args, draw) => {
    draw(); // draw up front to draw over the cell
    if (!dataRef.current) { return; }
    const { ctx, rect, col, row } = args;
    const rowData = dataRef.current[row];
    if (!rowData) { return; }
    const cellData = rowData.cells[columns[col].id];
    if (!cellData) { return; }
    if (!cellData.messages) { return; }
    if (cellData.messages.length < 1) { return; }
    // if (cellData.message_level !== "error") { return; }
    const size = 7;
    ctx.beginPath();
    ctx.moveTo(rect.x + rect.width - size, rect.y + 1);
    ctx.lineTo(rect.x + rect.width, rect.y + size + 1);
    ctx.lineTo(rect.x + rect.width, rect.y + 1);
    ctx.closePath();
    ctx.save();
    ctx.fillStyle = "#ff0000";
    ctx.fill();
    ctx.restore();
  }, [columns, dataRef]);

  return <>
    <DataEditor
      ref={gridRef}
      {...async_args}
      customRenderers={[DropdownCell, drawCell]}
      rowMarkers={"clickable-number"}
      gridSelection={gridSelection}
      // onVisibleRegionChanged={onScroll}
      onGridSelectionChange={onGridSelectionChange}
      onCellActivated={onCellActivated}
      onCellsEdited={onCellsEdited}
      // onRowMoved={onRowMoved}
      //onCellClicked={onCellClicked}
      onCellContextMenu={onCellContextMenu}
      onHeaderMenuClick={onHeaderMenuClick}
      // onPaste={true}
      // fillHandle={true}
      freezeColumns={grid.freezeColumns}
      highlightRegions={highlightRegions}
      drawCell={drawCell}
      width="100%"
      height={height}
      columns={cols}
      rows={numRows}
    />
    {showMenu !== undefined &&
      renderLayer(
        <div
          {...layerProps}
          style={{
            ...layerProps.style,
          }}>
          {showMenu.content}
        </div>
      )}
  </>;
}
