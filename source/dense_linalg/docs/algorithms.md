# The algorithms of `dense_linalg`: terms, the checked SVD and the kernels

## Why every answer is checked: an example

A matrix product state (MPS) simulator holds a quantum state as a chain
of small tensors, its **sites**, joined by **bonds**. After a gate on two
neighboring sites, it splits their product, the **gated pair** $\theta$,
back into two sites by an SVD:

1. $\theta$, with a left bond $a$ ($l$ values), a right bond $b$ ($r$
   values) and each site's qubit $s$, $t$, is read as a $2l \times 2r$
   matrix: rows $(a, s)$, columns $(t, b)$.
2. `Svd::of` factors it, and the $k$ largest values are kept:

   ```math
   \underbrace{\theta}_{2l \times 2r}
   \approx
   \underbrace{U}_{2l \times k}
   \,\underbrace{S}_{k \times k}\,
   \underbrace{V^\dagger}_{k \times 2r}
   ```

3. The factors are read back as two sites, $S$ joining one of them:

   ```text
   a ── A₁ ─── k ── B₂ ── b         A₁ = U·S, a site of shape [l, 2, k]
        │           │               B₂ = V†,  a site of shape [k, 2, r]
        s           t
   ```

The site without $S$ keeps lengths, since $V^\dagger$ has orthonormal
rows, and the simulator relies on that without checking it. It also relies
on the $k$ largest values being right. A wrong factor changes the state
silently, many thousands of times per run.

## Terms

### Matrices

- **Column-major:** a matrix stored column after column. In a matrix of
  `rows` rows, the entry in row `i` and column `j` sits at `i + rows·j`.
  For a $3 \times 2$ matrix, $a_{21}$ sits at $2 + 3 \cdot 1 = 5$:

  ```math
  \begin{bmatrix}
    a_{00} & a_{01} \\
    a_{10} & a_{11} \\
    a_{20} & a_{21}
  \end{bmatrix}
  \quad\text{is stored as}\quad
  \underbrace{a_{00}\;\; a_{10}\;\; a_{20}}_{\text{column 0}}
  \;\Big|\;
  \underbrace{a_{01}\;\; a_{11}\;\; a_{21}}_{\text{column 1}}
  ```

- **Adjoint** ($A^\dagger$): the matrix flipped across its diagonal, each
  entry replaced by its complex conjugate:
  $(A^\dagger)_{ij} = \overline{A_{ji}}$.

### Lengths and angles

- **Norm:** a vector's length,
  $\lVert v \rVert = \sqrt{\sum_i \lvert v_i \rvert^2}$. A matrix's
  **Frobenius norm** is the same over all its entries,
  $\lVert A \rVert_F = \sqrt{\sum_{i,j} \lvert A_{ij} \rvert^2}$.
- **Orthonormal:** vectors each of norm 1 and each perpendicular
  (**orthogonal**) to the others: their inner products $u_i^\dagger u_j$
  are 0. A matrix $Q$ whose columns are orthonormal ($Q^\dagger Q = I$)
  changes no length, $\lVert Q x \rVert = \lVert x \rVert$. A square such
  matrix is **unitary**.
- **Gram matrix** of some columns: the matrix of their inner products,
  $G = W^\dagger W$ for the columns $w_i$ of $W$. Its diagonal holds the
  squared norms, and it is diagonal when the columns are orthogonal.

### Decompositions

- **Singular value decomposition (SVD):**
  $A = U \operatorname{diag}(s) V^\dagger$. $U$ and $V$ have orthonormal
  columns (the **singular vectors**). $s$ holds the **singular values**,
  nonnegative, largest first. **Thin**: it keeps $r$ values, at most
  $\min(m, n)$ for an $m \times n$ matrix:

  ```text
       A        =      U      ·   diag(s)   ·       V†
     m × n           m × r         r × r          r × n
  ```

  Keeping the first $k$ values, with the first $k$ columns of $U$ and rows
  of $V^\dagger$ (a **truncation**, `Svd::truncated`), gives a closest
  matrix of rank $k$; it leaves out $\sqrt{s_k^2 + s_{k+1}^2 + \cdots}$ in
  the Frobenius norm.

- **Rank:** the number of nonzero singular values. A matrix is
  **rank-deficient** when it has fewer than its smaller side.
- **QR decomposition:** $A = Q R$. $Q$ has orthonormal columns. $R$ is
  **upper triangular** (zero below its diagonal), or **upper
  trapezoidal** when $A$ is wide:

  ```math
  \underbrace{\begin{bmatrix}
    \ast & \ast & \ast \\
    0 & \ast & \ast \\
    0 & 0 & \ast
  \end{bmatrix}}_{\text{upper triangular}}
  \qquad
  \underbrace{\begin{bmatrix}
    \ast & \ast & \ast & \ast \\
    0 & \ast & \ast & \ast
  \end{bmatrix}}_{\text{upper trapezoidal}}
  ```

- **LQ decomposition:** $A = L Q$, the QR's mirror image: $Q$ has
  orthonormal rows, and $L$ is **lower triangular** or **lower
  trapezoidal**. It is the QR of $A^\dagger$ read back.
- **Column-pivoted** QR ($A P = Q R$): before each step, it moves the
  remaining column of largest norm, the step's **pivot**, to the front;
  the permutation $P$ records the moves. So the small rows of $R$, those a
  rank-deficient matrix gives, come last. For a $3 \times 3$ matrix of
  rank 2, the last row is of rounding's size:

  ```math
  R =
  \begin{bmatrix}
    5.0 & \ast & \ast \\
    0 & 2.0 & \ast \\
    0 & 0 & 10^{-17}
  \end{bmatrix}
  ```

### Steps of the decompositions

- **Householder reflection** (a **reflector**): the unitary
  $H = I - 2 v v^\dagger / (v^\dagger v)$, which mirrors vectors across
  the plane perpendicular to $v$, chosen so that one column becomes zero
  below its first entry. A QR applies one per step;
  [`householder_reflectors.rs`](../src/kernels/matrixmultiply_householder/householder_reflectors.rs)
  draws a whole step.
- **Rotation** (a Jacobi rotation): the unitary that turns two columns
  in their own plane, by the angle that makes them orthogonal.
  [`rotation.rs`](../src/svd/jacobi/rotation.rs) gives a worked example.

### Floating point

- **Rounding** and **$\varepsilon$:** every floating-point operation may
  be off by a relative $\varepsilon = 2^{-52} \approx 2.2 \times 10^{-16}$
  (`f64::EPSILON`). Values of **rounding's size** (about $\varepsilon$
  times the matrix's largest) cannot be told apart from 0.
- **Subnormal:** an `f64` below the smallest normal one,
  `f64::MIN_POSITIVE` (about $2.2 \times 10^{-308}$, the floor of the
  **normal range**). It keeps fewer significant digits the smaller it is.
- **Cancellation:** the loss of digits when two nearly equal numbers are
  subtracted: $1.2345678 - 1.2345612 = 0.0000066$ keeps 2 of 8 digits. So
  an update by subtraction drifts, and must at times be recomputed.
- **Well conditioned:** a problem whose answer a small change of its
  input changes little. On an **ill-conditioned** one, rounding errors
  are magnified.

## The checked SVD

[`Svd::of`](../src/svd.rs) reduces the matrix to a smaller one of full
rank, factors that one by rotations, and carries its SVD back, as Drmač and
Veselić do. Its doc states its guarantees, and
[`svd.rs`](../src/svd.rs)'s header draws the steps:

| Step                   | How                                                                                                                             | Why                                                                                                                                                                                                                             |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1. Zero matrix         | One value, 0, and the first unit vectors.                                                                                       | It has no rank to keep and no largest entry to scale by.                                                                                                                                                                        |
| 2. Wide matrix         | Factored through its adjoint.                                                                                                   | The rotated columns are then the shorter side.                                                                                                                                                                                  |
| 3. Scaling             | By a power of two when the largest entry is far from 1, giving the tall matrix $B$.                                             | The largest squared norms neither overflow nor underflow. It rounds only entries it takes below the normal range.                                                                                                               |
| 4. Trim                | The pivoted QR $B P = Q R$; drops the rows of $R$ of smallest norm while their joint norm is of rounding.                       | The rest, $W = (R_{\text{kept}} P^\mathsf{T})^\dagger$, has full rank. Rows are chosen by norm, not by pivot: the pivoting keeps $\lvert R_{ii} \rvert$ nonincreasing only to within about $\sqrt{\varepsilon}/2$ of the pivot. |
| 5. Rotations           | $W$'s columns rotated in pairs until orthogonal: $W = U_W \operatorname{diag}(s) V_W^\dagger$.                                  | When $W$'s columns scaled to unit norm are well conditioned, rotations find small values about as accurately, relative to their size, as large ones. A pair still rotating at the cap of sweeps is reported as a failure.       |
| 6. Left vectors        | $B$'s left vectors are $Q_{\text{kept}} V_W$, by $Q$'s reflectors; its right vectors are $U_W$.                                 | Cheaper than forming $Q$. The reflectors act on the answer's $r$ columns alone, and skip those after the last kept row.                                                                                                         |
| Checks, on each answer | Reconstruction and orthonormality, each within a bound that grows with the matrix's size, as [`Svd::of`](../src/svd.rs) states. | No SVD is trusted: a library's has answered wrong factors without a failure.                                                                                                                                                    |

[`svd/checks.rs`](../src/svd/checks.rs) gives the checks, and
[`svd/jacobi.rs`](../src/svd/jacobi.rs) the rotations.

## The kernels: matrixmultiply's product and the Householder QRs

The crate computes its products and QR decompositions through the
crate-private trait [`Kernels`](../src/kernels.rs). Its implementation,
[`kernels/matrixmultiply_householder.rs`](../src/kernels/matrixmultiply_householder.rs),
takes the product from matrixmultiply. The QRs are the crate's own
Householder reflections,
[`householder_reflectors.rs`](../src/kernels/matrixmultiply_householder/householder_reflectors.rs).
Their reflectors scale a column by a power of two when its squared norm
may underflow or overflow, so [`Qr::of`](../src/qr.rs) keeps each column
to rounding of its own norm. The pivoted QR's column norms are downdated,
which costs the trim the allowance of step 4; that file's `ColumnNorms`
says why.
