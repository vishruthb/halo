"""Halo's environmental GRPO with the ``cocsim`` environment registered: the stock script's ``main``, run in this
process so the Ray actors receive the ``cocsim`` factory as an import of ``competition.cocsim.environment``.
Launch from the repository root, so every actor imports the package:
    python -m competition.cocsim.env_grpo <config>
    torchrun --nproc_per_node=N -m competition.cocsim.env_grpo <config>
"""

from halo.entrypoints.script import with_distributed_teardown
from scripts.training.grpo.environmental import main

from . import environment  # noqa: F401 - registers the cocsim environment

if __name__ == "__main__":
    with_distributed_teardown(main)()
