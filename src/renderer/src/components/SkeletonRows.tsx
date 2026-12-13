export default function SkeletonRows({ rows = 3 }: { rows?: number }): React.ReactElement {
  return (
    <>
      {Array.from({ length: rows }).map((_, rowIndex) => (
        <div className="skeleton-row" key={`skeleton-${rowIndex}`}>
          <div className="skeleton-line" />
          <div className="skeleton-line" />
          <div className="skeleton-line" />
          <div className="skeleton-line" />
        </div>
      ))}
    </>
  )
}
