import json
import sys

from vtkmodules.vtkFiltersCore import vtkCleanPolyData
from vtkmodules.vtkIOOCCT import vtkOCCTReader


def main():
    path, triangle_limit = sys.argv[1:]
    reader = vtkOCCTReader()
    reader.SetFileName(path)
    reader.ReadWireOff()
    reader.RelativeDeflectionOff()
    reader.SetLinearDeflection(0.05)
    errors = []
    reader.AddObserver("ErrorEvent", lambda *_: errors.append("OCCT failed to read the STEP model"))
    reader.Update()
    if errors or reader.GetErrorCode():
        raise ValueError("OCCT failed to read the STEP model")

    blocks = reader.GetOutputDataObject(0).NewIterator()
    blocks.VisitOnlyLeavesOn()
    blocks.SkipEmptyNodesOn()
    blocks.InitTraversal()
    parts = []
    while not blocks.IsDoneWithTraversal():
        part = blocks.GetCurrentDataObject()
        if not part.IsA("vtkPolyData"):
            raise ValueError("Unsupported STEP representation")
        if part.GetNumberOfCells():
            parts.append(part)
        blocks.GoToNextItem()
    if len(parts) != 1:
        raise ValueError("STEP import requires one tessellated solid part")

    cleaner = vtkCleanPolyData()
    cleaner.SetInputData(parts[0])
    cleaner.ToleranceIsAbsoluteOn()
    cleaner.SetAbsoluteTolerance(0.0000001)
    cleaner.Update()
    part = cleaner.GetOutput()
    count = part.GetNumberOfCells()
    if not 0 < count <= int(triangle_limit):
        raise ValueError("STEP tessellation is empty or exceeds the triangle limit")
    triangles = []
    for index in range(count):
        cell = part.GetCell(index)
        if cell.GetCellType() != 5:
            raise ValueError("STEP tessellation contains a non-triangular cell")
        triangles.append([cell.GetPointId(vertex) for vertex in range(3)])
    vertices = [part.GetPoint(index) for index in range(part.GetNumberOfPoints())]
    print("ATK_STEP_MESH " + json.dumps({"vertices_mm": vertices, "triangles": triangles}, allow_nan=False))


main()
