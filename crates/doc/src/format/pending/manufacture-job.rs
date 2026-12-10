//! A design can hold a manufacturing job (docs/manufacture.md): a `manufacture` object with its
//! tool library (`tools`), setups (`setups`: work frame, work offset written as `"G54"` to
//! `"G59"`, stock and clearance height) and operations (`operations`: face, contour, pocket or
//! drill, each naming its setup, tool and sketch). Toolpaths are planned from it and never
//! saved. Older designs need no transformation: they have no job, and a design without one
//! saves no `manufacture` key. The last release warns about the newer format number, opens the
//! design without the job and keeps the job for its next save.
