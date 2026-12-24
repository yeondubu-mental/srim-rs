import datetime
import os
from typing import Any, Dict, List, Optional, Union

_Path = Union[str, "os.PathLike[str]"]
_Date = Union[str, datetime.date]
_Choices = Union[str, Dict[str, Any]]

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
    scoef03: Optional[_Path] = None,
    cascade_file: Optional[bool] = None,
    date: Optional[_Date] = None,
    resume: Optional[_Path] = None,
    previous: Optional[_Path] = None,
    write_distributions: bool = True,
) -> Dict[str, Any]: ...
def run_sr(
    sr_in: _Path,
    out_dir: _Path,
    *,
    gui_report: bool = False,
    scoef03: Optional[_Path] = None,
    date: Optional[_Date] = None,
) -> Dict[str, Any]: ...
def sr_report(
    sr_in_path_or_text: Union[_Path, bytes],
    *,
    gui_report: bool = False,
    scoef03: Optional[_Path] = None,
    date: Optional[_Date] = None,
) -> bytes: ...
def stopping_table(trim_in_path: _Path, *, scoef03: Optional[_Path] = None) -> Dict[str, Any]: ...
def convert_events(report: _Path, trim_dat: _Path) -> Dict[str, Any]: ...
def build_trim_in(choices_json: _Choices) -> bytes: ...
def build_sr_in(choices_json: _Choices) -> bytes: ...
def build_trim_cfg(
    choices_json: Optional[_Choices] = None,
    *,
    recoil_limit: Optional[int] = None,
    base: Optional[Union[_Path, bytes]] = None,
) -> bytes: ...
def tin_compound_correction(
    compound: str, ion_z: int, *, compound_source_line: Optional[int] = None
) -> Dict[str, Any]: ...
def sr_compound_correction(
    compound: str, ion_z: int, *, compound_source_line: Optional[int] = None
) -> Dict[str, Any]: ...
def element_defaults(z: int) -> Dict[str, Any]: ...
def list_compounds() -> List[Dict[str, Any]]: ...
def verify_reference(reference_dir: _Path, *, threads: Optional[int] = None) -> Dict[str, Any]: ...
