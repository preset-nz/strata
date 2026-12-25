import { keepPreviousData, useQuery } from "@tanstack/react-query"
import { type BatchSummary, getBatch } from "@/features/library/api"

/** `keepPrevious` shows the last batch's details until the new ones arrive. */
export function useBatchDetails(
  id: string | null,
  keepPrevious = false
): BatchSummary | null {
  const { data } = useQuery({
    queryKey: ["batch", id],
    queryFn: () => (id === null ? Promise.resolve(null) : getBatch(id)),
    enabled: id !== null,
    staleTime: 30_000,
    placeholderData: keepPrevious && id !== null ? keepPreviousData : undefined,
  })
  return data ?? null
}
