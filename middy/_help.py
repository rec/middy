"""Short display signatures for Python implementations of the public API."""

import inspect
from collections.abc import Callable, Iterator
from types import ModuleType
from typing import get_origin

from pydantic import BaseModel


def function[**P, T](fn: Callable[P, T]) -> Callable[P, T]:
    """Keep the original annotations and calling convention intact."""
    fn.__dict__["__signature__"] = _short_signature(fn)
    return fn


def public_class[T](cls: type[T]) -> type[T]:
    """Format the constructor and methods defined by this class only."""
    if issubclass(cls, BaseModel):
        cls.__signature__ = _Constructor(_short_signature(cls))  # ty: ignore[invalid-assignment]
    for name, member in vars(cls).items():
        if name.startswith("_") and not name.endswith("__"):
            continue
        if isinstance(member, property):
            member = member.fget
        if inspect.isfunction(member) and member.__module__ == cls.__module__:
            function(member)
            if member.__module__ in ("middy._clients", "middy._errors"):
                member.__module__ = "middy.midi"
    return cls


def _short_signature(fn: Callable[..., object]) -> inspect.Signature:
    signature = inspect.signature(fn)
    result = signature.return_annotation
    # Resolve simple public return types without evaluating forward references
    # or importing optional dependencies.
    if result == "None":
        result = None
    elif get_origin(result) is Iterator:
        result = Iterator
    elif inspect.isfunction(fn) and isinstance(result, str):
        module, _, name = result.partition(".")
        namespace = fn.__globals__.get(module)
        if isinstance(namespace, ModuleType) and name.isidentifier():
            result = vars(namespace).get(name, result)
    return signature.replace(
        parameters=[
            p.replace(annotation=inspect.Parameter.empty)
            for p in signature.parameters.values()
        ],
        return_annotation=result,
    )


class _Constructor:
    """Keep the model signature off instances, especially callable NoteNamers."""

    def __init__(self, signature: inspect.Signature) -> None:
        self.signature = signature

    def __get__(self, instance: object, owner: type) -> inspect.Signature:
        if instance is not None:
            raise AttributeError("__signature__")
        return self.signature
