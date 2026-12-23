import datetime
import os
from typing import Any, Dict, Optional, Union

_Path = Union[str, "os.PathLike[str]"]
_Date = Union[str, datetime.date]

__version__: str

class SrimError(Exception):
    code: Optional[int]

def run_trim(
    trim_in: _Path,
    out_dir: _Path,
    *,
    fast: bool = False,
    threads: Optional[int] = None,
    write_3d: bool = False,
    cfg: Optional[_Path] = None,
    cascade_file: Optional[bool] = None,
    date: Optional[_Date] = None,
    resume: Optional[_Path] = None,
    previous: Optional[_Path] = None,
) -> Dict[str, Any]: ...
def run_sr(sr_in: _Path, out_dir: _Path, *, gui_report: bool = False, date: Optional[_Date] = None) -> Dict[str, Any]: ...
def sr_report(sr_in_path_or_text: Union[_Path, bytes], *, gui_report: bool = False, date: Optional[_Date] = None) -> bytes: ...
def stopping_table(trim_in_path: _Path) -> Dict[str, Any]: ...
def verify_reference(reference_dir: _Path, *, threads: Optional[int] = None) -> Dict[str, Any]: ...
