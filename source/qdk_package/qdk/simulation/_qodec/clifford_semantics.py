from collections.abc import Mapping
import re

from paulimer import CliffordUnitary, DensePauli, SparsePauli


def pauli(expression: str, width: int = 0) -> DensePauli:
    if width < 0:
        raise ValueError("Pauli width must be nonnegative")
    text = expression.replace("_", "").replace("*", " ").strip()
    indices = [int(index) for index in re.findall(r"[IXYZ](\d+)", text)]
    declared_width = (
        max(indices) + 1 if indices else sum(character in "IXYZ" for character in text)
    )
    text = re.sub(r"I\d+", "", text).strip()
    if text in ("", "+", "-", "i", "+i", "-i"):
        text += "I"
    operator = SparsePauli(text)
    return DensePauli.from_sparse(operator, max(width, declared_width))


def clifford_tableau(generators: Mapping[str, str], width: int) -> CliffordUnitary:
    if width < 0:
        raise ValueError("Clifford width must be nonnegative")
    images = {}
    for index in range(width):
        for basis in ("X", "Z"):
            generator = pauli(f"{basis}_{index}", width)
            images[generator.characters] = generator
    for source, target in generators.items():
        generator = pauli(source, width)
        if generator.phase != 1 or generator.characters not in images:
            raise NotImplementedError(
                "Clifford keys must be individual X or Z generators"
            )
        image = pauli(target, width)
        if image.size != width or image.phase not in (1, -1):
            raise ValueError(
                "Clifford images must be Hermitian Paulis of the declared width"
            )
        images[generator.characters] = image
    ordered_images = list(images.values())
    for index, image in enumerate(ordered_images):
        for previous in range(index):
            paired = index // 2 == previous // 2
            if image.commutes_with(ordered_images[previous]) == paired:
                raise ValueError("Clifford images must preserve generator commutation")
    return CliffordUnitary.from_images(ordered_images)
